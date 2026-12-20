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
/// Cap on the layout attribute undo history (whole-document snapshots).
const LAYOUT_EDIT_HISTORY_LIMIT: usize = 100;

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

/// Turn an interop hit into the declaration shape the chooser dialog expects.
///
/// The interop resolver knows the target file and line but not the columns of
/// the name, so the indexed text is scanned for the first occurrence of the
/// name on that line. Without a text match the whole line is selected.
fn interop_declaration(
    decl: &crate::javakotlin::Decl,
    files: &[(String, String)],
) -> crate::resources::Declaration {
    let mut name_start_col = 1;
    let mut name_end_col = decl.name.chars().count() + 1;
    if let Some((_, text)) = files.iter().find(|(path, _)| path == &decl.path) {
        if let Some(line) = text.lines().nth(decl.line.saturating_sub(1)) {
            if let Some(byte) = line.find(&decl.name) {
                name_start_col = line[..byte].chars().count() + 1;
                name_end_col = name_start_col + decl.name.chars().count();
            }
        }
    }
    crate::resources::Declaration {
        path: PathBuf::from(&decl.path),
        line: decl.line,
        name_start_col,
        name_end_col,
        value: decl.name.clone(),
        qualified: false,
    }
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

/// Terminate `pid` and its descendants, never other processes.
///
/// Windows has no signal for a console-less child tree, so `taskkill /T`
/// targets exactly this build's PID. A global `taskkill /IM java.exe` would
/// also stop unrelated builds and the Gradle daemon, so it is never used.
/// Returns whether the OS reported the tree as stopped.
fn kill_process_tree(pid: u32) -> bool {
    if pid == 0 {
        return false;
    }
    #[cfg(windows)]
    {
        let mut command = Command::new("taskkill");
        command.args(["/PID", &pid.to_string(), "/T", "/F"]);
        crate::processext::hide_window(&mut command);
        return command
            .output()
            .map(|output| output.status.success())
            .unwrap_or(false);
    }
    #[cfg(not(windows))]
    {
        let _ = pid;
        false
    }
}

/// AGP's manifest-merger blame report for `variant`, when the build wrote one.
///
/// AGP nests it under `manifest_merge_blame_file/<variant>/<task>/`; the task
/// directory name changes between AGP releases, so the file is found by name.
fn manifest_blame_report(variant: &crate::sync::Variant) -> Option<PathBuf> {
    let base = variant
        .module_dir
        .join("build")
        .join("intermediates")
        .join("manifest_merge_blame_file")
        .join(&variant.name);
    let mut found = None;
    walk_android_files(&base, &mut |file| {
        if found.is_some() {
            return;
        }
        let name = file
            .file_name()
            .and_then(|name| name.to_str())
            .unwrap_or("");
        if name.starts_with("manifest-merger-blame-") && name.ends_with("-report.txt") {
            found = Some(file.to_path_buf());
        }
    });
    found
}

/// Rough download-plus-unpack size for an SDK package, for the disk check.
fn estimated_install_bytes(package: &str) -> u64 {
    const MIB: u64 = 1024 * 1024;
    if package.contains("system-images") {
        2_048 * MIB
    } else if package.contains("platforms") {
        512 * MIB
    } else if package.contains("build-tools") {
        256 * MIB
    } else {
        128 * MIB
    }
}

/// Free bytes on the volume containing `path`.
#[cfg(windows)]
fn free_disk_bytes(path: &Path) -> Option<u64> {
    use std::os::windows::ffi::OsStrExt;

    #[link(name = "kernel32")]
    extern "system" {
        fn GetDiskFreeSpaceExW(
            directory: *const u16,
            free_to_caller: *mut u64,
            total: *mut u64,
            free_total: *mut u64,
        ) -> i32;
    }

    let wide: Vec<u16> = path
        .as_os_str()
        .encode_wide()
        .chain(std::iter::once(0))
        .collect();
    let mut free = 0u64;
    let ok = unsafe {
        GetDiskFreeSpaceExW(
            wide.as_ptr(),
            &mut free,
            std::ptr::null_mut(),
            std::ptr::null_mut(),
        )
    };
    if ok != 0 {
        Some(free)
    } else {
        None
    }
}

#[cfg(not(windows))]
fn free_disk_bytes(_path: &Path) -> Option<u64> {
    None
}

/// Private bytes and working set of one process, when it can be opened.
#[cfg(windows)]
fn process_memory(pid: u32) -> Option<(u64, u64)> {
    use std::ffi::c_void;

    #[link(name = "kernel32")]
    extern "system" {
        fn OpenProcess(access: u32, inherit: i32, pid: u32) -> *mut c_void;
        fn CloseHandle(handle: *mut c_void) -> i32;
        fn GetCurrentProcess() -> *mut c_void;
    }

    #[link(name = "psapi")]
    extern "system" {
        fn GetProcessMemoryInfo(
            process: *mut c_void,
            counters: *mut ProcessMemoryCountersEx,
            size: u32,
        ) -> i32;
    }

    /// `PROCESS_MEMORY_COUNTERS_EX`; the EX form adds `private_usage`.
    #[repr(C)]
    struct ProcessMemoryCountersEx {
        cb: u32,
        page_fault_count: u32,
        peak_working_set_size: usize,
        working_set_size: usize,
        quota_peak_paged_pool_usage: usize,
        quota_paged_pool_usage: usize,
        quota_peak_non_paged_pool_usage: usize,
        quota_non_paged_pool_usage: usize,
        pagefile_usage: usize,
        peak_pagefile_usage: usize,
        private_usage: usize,
    }

    const PROCESS_QUERY_LIMITED_INFORMATION: u32 = 0x1000;
    let current = pid == std::process::id();
    let handle = if current {
        // The pseudo-handle of this process must not be closed.
        unsafe { GetCurrentProcess() }
    } else {
        unsafe { OpenProcess(PROCESS_QUERY_LIMITED_INFORMATION, 0, pid) }
    };
    if handle.is_null() {
        return None;
    }
    let mut counters = ProcessMemoryCountersEx {
        cb: std::mem::size_of::<ProcessMemoryCountersEx>() as u32,
        page_fault_count: 0,
        peak_working_set_size: 0,
        working_set_size: 0,
        quota_peak_paged_pool_usage: 0,
        quota_paged_pool_usage: 0,
        quota_peak_non_paged_pool_usage: 0,
        quota_non_paged_pool_usage: 0,
        pagefile_usage: 0,
        peak_pagefile_usage: 0,
        private_usage: 0,
    };
    let ok = unsafe { GetProcessMemoryInfo(handle, &mut counters, counters.cb) };
    if !current {
        unsafe { CloseHandle(handle) };
    }
    if ok == 0 {
        None
    } else {
        Some((
            counters.private_usage as u64,
            counters.working_set_size as u64,
        ))
    }
}

#[cfg(not(windows))]
fn process_memory(_pid: u32) -> Option<(u64, u64)> {
    None
}

/// Run one `adb ...` argument vector hidden.
fn run_adb_args(adb: &Path, args: &[String]) -> Result<(), String> {
    run_adb_args_output(adb, args).map(|_| ())
}

/// Run one `adb ...` argument vector hidden and return its combined output.
fn run_adb_args_output(adb: &Path, args: &[String]) -> Result<String, String> {
    let mut process = if cfg!(windows)
        && matches!(
            adb.extension().and_then(|extension| extension.to_str()),
            Some("bat" | "cmd")
        )
    {
        let mut process = Command::new("cmd.exe");
        process.arg("/C").arg(adb);
        process
    } else {
        Command::new(adb)
    };
    process
        .args(args.iter().skip(1))
        .stdin(Stdio::null())
        .stdout(Stdio::piped())
        .stderr(Stdio::piped());
    crate::processext::hide_window(&mut process);
    let output = process
        .output()
        .map_err(|error| format!("Could not run adb: {error}"))?;
    let mut text = String::from_utf8_lossy(&output.stdout).to_string();
    text.push_str(&String::from_utf8_lossy(&output.stderr));
    if !output.status.success() {
        return Err(format!("adb failed: {}", text.trim()));
    }
    Ok(text)
}

/// Run one shell command line hidden (Windows `cmd /C`, else `sh -c`).
fn run_shell_line(command: &str) -> Result<(), String> {
    if cfg!(windows) {
        run_shell_args(&[
            "cmd".to_string(),
            "/C".to_string(),
            command.to_string(),
        ])
    } else {
        run_shell_args(&["sh".to_string(), "-c".to_string(), command.to_string()])
    }
}

/// Run one before-launch command hidden.
fn run_shell_args(command: &[String]) -> Result<(), String> {
    let Some(program) = command.first() else {
        return Err("empty before-launch command".to_string());
    };
    let is_script = cfg!(windows)
        && matches!(
            Path::new(program)
                .extension()
                .and_then(|extension| extension.to_str()),
            Some("bat" | "cmd")
        );
    let mut process = if is_script {
        let mut process = Command::new("cmd.exe");
        process.arg("/C").arg(program);
        process
    } else {
        Command::new(program)
    };
    process
        .args(&command[1..])
        .stdin(Stdio::null())
        .stdout(Stdio::null())
        .stderr(Stdio::null());
    crate::processext::hide_window(&mut process);
    let status = process
        .status()
        .map_err(|error| format!("Could not run the before-launch task: {error}"))?;
    if status.success() {
        Ok(())
    } else {
        Err(format!("before-launch task failed ({status})"))
    }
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
    /// Stable identity of this open buffer, unique for the process lifetime.
    /// A save or reload keeps it; closing and reopening the path gets a new one.
    pub id: u64,
    pub text: String,
    /// Monotonic revision of `text`: bumped by every recorded edit, undo, redo,
    /// reload and revert. Consumers can discard results older than this.
    pub version: u64,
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
}

/// Next stable document id, unique for the process lifetime.
fn next_document_id() -> u64 {
    static NEXT: std::sync::atomic::AtomicU64 = std::sync::atomic::AtomicU64::new(1);
    NEXT.fetch_add(1, std::sync::atomic::Ordering::Relaxed)
}

impl Document {
    pub fn open(path: &Path) -> std::io::Result<Self> {
        let bytes = fs::read(path)?;
        let decoded = crate::encoding::decode(&bytes);
        let text = decoded.text;
        Ok(Self {
            path: path.to_path_buf(),
            id: next_document_id(),
            version: 0,
            encoding: decoded.encoding,
            saved_text: text.clone(),
            mirror: text.clone(),
            text,
            history: EditHistory::new(),
            caret: 0,
            anchor: 0,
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
            self.version += 1;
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
        if self.text != self.saved_text {
            self.version += 1;
        }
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

    /// Record a text change made through the editor widget. Returns true when
    /// the buffer actually changed, so callers can track edit locations.
    pub fn record_typed_change(&mut self, before: Caret, after: Caret) -> bool {
        if self.text == self.mirror {
            return false;
        }
        self.history
            .record(&self.mirror, &self.text, EditKind::Typing, before, after);
        self.version += 1;
        self.refresh_mirror();
        true
    }

    /// Record an application command (duplicate line, toggle comment, ...) as a
    /// single undo step.
    pub fn record_command(&mut self, old: &str, before: Caret, after: Caret) {
        self.history
            .record(old, &self.text, EditKind::Command, before, after);
        self.version += 1;
        self.refresh_mirror();
    }

    pub fn undo(&mut self) -> Option<Caret> {
        let caret = self.history.undo(&mut self.text)?;
        self.version += 1;
        self.refresh_mirror();
        Some(caret)
    }

    pub fn redo(&mut self) -> Option<Caret> {
        let caret = self.history.redo(&mut self.text)?;
        self.version += 1;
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
    /// The in-flight sync was canceled and its result discarded.
    Canceled {
        reason: String,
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

// --------------------------------------------------------------------- runs

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum RunPhase {
    Idle,
    Running,
    Succeeded,
    Failed,
    Cancelled,
}

/// What one run attempt used, kept so Rerun repeats it exactly instead of
/// reading the current configuration selection again (RS-195).
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct LastRun {
    /// Project root the run belonged to.
    pub project: PathBuf,
    /// Gradle task, including the variant.
    pub task: String,
    /// Module directory passed for the APK lookup.
    pub module_dir: Option<PathBuf>,
    /// Explicitly selected device serial.
    pub device: Option<String>,
    /// Extra Gradle flags (`--offline`, `--rerun`, ...).
    pub extra: Vec<String>,
}

pub struct Run {
    pub task: String,
    pub phase: RunPhase,
    pub exit_code: Option<i32>,
    pub log: LogBuffer,
    /// When the child started, for the elapsed-time display.
    pub started: Option<std::time::Instant>,
    child: Option<Child>,
    /// PID of the build child, kept so cancellation can target its tree.
    pid: u32,
    rx: Receiver<String>,
}

impl Run {
    pub fn start(
        cli: &Path,
        project: &Path,
        task: &str,
        module_dir: Option<&Path>,
        device: Option<&str>,
        extra: &[String],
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
        command.args(extra);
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
        let pid = child.id();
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
            started: Some(std::time::Instant::now()),
            child: Some(child),
            pid,
            rx,
        })
    }

    pub fn is_running(&self) -> bool {
        self.phase == RunPhase::Running
    }

    /// Stop the running build and its Gradle descendants.
    ///
    /// Only the process tree rooted at this build's child is terminated -
    /// never every `java.exe` - so unrelated builds and daemons keep running.
    /// The child is then awaited with a bounded timeout and killed directly if
    /// the tree kill did not report an exit.
    pub fn cancel(&mut self) {
        let tree_stopped = kill_process_tree(self.pid);
        if let Some(mut child) = self.child.take() {
            let deadline =
                std::time::Instant::now() + std::time::Duration::from_secs(5);
            let mut exited = false;
            loop {
                match child.try_wait() {
                    Ok(Some(_)) => {
                        exited = true;
                        break;
                    }
                    Ok(None) if std::time::Instant::now() < deadline => {
                        std::thread::sleep(std::time::Duration::from_millis(25));
                    }
                    _ => break,
                }
            }
            if !exited {
                let _ = child.kill();
                let _ = child.wait();
            }
        }
        self.phase = RunPhase::Cancelled;
        let note = if tree_stopped {
            "run cancelled"
        } else {
            "run cancelled; the process tree could not be confirmed stopped"
        };
        self.log.push(format!("[rstudio] {note}"));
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
    /// Only match whole words, so `name` does not match `username`.
    pub whole_words: bool,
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

/// Value of one attribute in a raw XML tag string.
fn attribute_value(tag: &str, name: &str) -> Option<String> {
    let needle = format!("{name}=\"");
    let start = tag.find(&needle)? + needle.len();
    let rest = &tag[start..];
    let end = rest.find('"')?;
    Some(rest[..end].to_string())
}

/// Rough member kind from a completion item's detail, used for ranking.
fn completion_kind(item: &crate::lsp::CompletionItem) -> String {
    let detail = item.detail.as_deref().unwrap_or("");
    if detail.contains("fun ") || detail.ends_with("()") {
        "method".to_string()
    } else if detail.contains("val ") || detail.contains("var ") {
        "property".to_string()
    } else if detail.contains("class ") || detail.contains("interface ") {
        "class".to_string()
    } else {
        String::new()
    }
}

/// Identifier being typed immediately before the caret.
fn typed_prefix(text: &str, caret: usize) -> String {
    let chars: Vec<char> = text.chars().take(caret).collect();
    let mut start = chars.len();
    while start > 0 && (chars[start - 1].is_alphanumeric() || chars[start - 1] == '_') {
        start -= 1;
    }
    chars[start..].iter().collect()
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

/// One-line summary of generation problems for a banner or error message.
fn problems_summary(problems: &[String]) -> String {
    let shown = problems
        .iter()
        .take(3)
        .cloned()
        .collect::<Vec<_>>()
        .join("; ");
    if problems.len() > 3 {
        format!("{shown} (+{} more)", problems.len() - 3)
    } else {
        shown
    }
}

/// Revert one recorded source edit inside `current`, keeping other changes.
///
/// The span that changed between `before` and `after` is isolated and swapped
/// back. When the document no longer contains that span, `None` is returned so
/// the caller can stop instead of guessing.
fn revert_source_edit(current: &str, before: &str, after: &str) -> Option<String> {
    if current == after {
        return Some(before.to_string());
    }
    let prefix = common_prefix_len(before, after);
    let suffix = common_suffix_len(&before[prefix..], &after[prefix..]);
    let removed = &before[prefix..before.len() - suffix];
    let inserted = &after[prefix..after.len() - suffix];
    // A pure deletion has no anchor to locate in the edited document.
    if inserted.is_empty() {
        return None;
    }
    let search_from = prefix.min(current.len());
    let index = current[search_from..]
        .find(inserted)
        .map(|offset| offset + search_from)
        .or_else(|| current.find(inserted))?;
    let mut out = String::with_capacity(current.len() + removed.len());
    out.push_str(&current[..index]);
    out.push_str(removed);
    out.push_str(&current[index + inserted.len()..]);
    Some(out)
}

/// Byte length of the common prefix, on char boundaries.
fn common_prefix_len(left: &str, right: &str) -> usize {
    let mut length = 0;
    for (a, b) in left.chars().zip(right.chars()) {
        if a != b {
            break;
        }
        length += a.len_utf8();
    }
    length
}

/// Byte length of the common suffix, on char boundaries.
fn common_suffix_len(left: &str, right: &str) -> usize {
    let mut length = 0;
    for (a, b) in left.chars().rev().zip(right.chars().rev()) {
        if a != b {
            break;
        }
        length += a.len_utf8();
    }
    length
}

/// Parse `git log --decorate --name-status` into history entries.
///
/// Each `commit <hash> (decoration)` block yields one entry: author and date
/// from the headers, the first message line as subject, refs from the
/// decoration and the tab-separated name-status rows as changed files.
fn parse_git_history(text: &str) -> Vec<crate::gitlog::CommitEntry> {
    use crate::gitlog::{parse_name_status, parse_refs, Commit, CommitEntry};

    let mut entries: Vec<CommitEntry> = Vec::new();
    let mut current: Option<CommitEntry> = None;
    let mut in_header = false;

    for line in text.lines() {
        if let Some(rest) = line.strip_prefix("commit ") {
            if let Some(entry) = current.take() {
                entries.push(entry);
            }
            let hash = rest.split_whitespace().next().unwrap_or("").to_string();
            if hash.is_empty() {
                in_header = false;
                continue;
            }
            current = Some(CommitEntry {
                commit: Commit {
                    short: hash.chars().take(7).collect(),
                    hash,
                    author: String::new(),
                    date: String::new(),
                    message: String::new(),
                },
                files: Vec::new(),
                refs: parse_refs(line),
            });
            in_header = true;
            continue;
        }
        let Some(entry) = current.as_mut() else {
            continue;
        };
        if let Some(author) = line.strip_prefix("Author: ") {
            entry.commit.author = author
                .split('<')
                .next()
                .unwrap_or(author)
                .trim()
                .to_string();
            continue;
        }
        if let Some(date) = line.strip_prefix("Date:") {
            entry.commit.date = date.trim().to_string();
            continue;
        }
        if in_header {
            if line.trim().is_empty() {
                in_header = false;
            }
            continue;
        }
        if line.contains('\t') {
            entry.files.extend(parse_name_status(line));
        } else if entry.commit.message.is_empty() && !line.trim().is_empty() {
            entry.commit.message = line.trim().to_string();
        }
    }
    if let Some(entry) = current.take() {
        entries.push(entry);
    }
    entries
}

/// Milliseconds since the UNIX epoch, for the session heartbeat.
fn now_ms() -> u64 {
    std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .map(|elapsed| elapsed.as_millis() as u64)
        .unwrap_or(0)
}

/// Capability token from time, process id and an address.
///
/// Not cryptographic: the snapshot file is protected by the user profile ACL,
/// and the token only keeps another local tool from picking it up by accident.
fn new_session_token() -> String {
    use std::hash::{Hash, Hasher};
    let mut hasher = std::collections::hash_map::DefaultHasher::new();
    std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .map(|elapsed| elapsed.as_nanos())
        .unwrap_or(0)
        .hash(&mut hasher);
    std::process::id().hash(&mut hasher);
    (&hasher as *const _ as usize).hash(&mut hasher);
    format!("{:016x}{:08x}", hasher.finish(), std::process::id())
}

/// Stable name of an inspection severity for the profile.
fn severity_name(severity: crate::inspections::Severity) -> String {
    use crate::inspections::Severity;
    match severity {
        Severity::Error => "error",
        Severity::Warning => "warning",
        Severity::WeakWarning => "Weak warning",
        Severity::Hint => "hint",
    }
    .to_string()
}

/// Whether a compiler diagnostic path names `active`.
///
/// Absolute, relative and bare-file forms are accepted; an unrelated file
/// with a different name never matches.
fn diagnostic_for_path(reported: &str, active: &Path) -> bool {
    let reported = reported.replace('\\', "/");
    let active = active.display().to_string().replace('\\', "/");
    reported == active
        || active.ends_with(&format!("/{reported}"))
        || reported.ends_with(&format!("/{active}"))
}

/// Parse a small extension manifest:
/// `id`/`name`/`version`/`api`/`permissions`/`entry` key/value lines.
fn parse_extension_manifest(text: &str) -> Result<crate::extsdk::Manifest, String> {
    use crate::extsdk::{ApiVersion, Manifest};

    let document = crate::tomlmini::parse(text);
    let field = |key: &str| {
        crate::tomlmini::get(&document, key)
            .map(str::trim)
            .unwrap_or("")
    };
    let api_text = field("api");
    let api = ApiVersion::parse(api_text)
        .ok_or_else(|| format!("invalid api {api_text:?}; use major.minor"))?;
    let mut permissions = Vec::new();
    for part in field("permissions").split([',', ';', ' ']) {
        let part = part.trim();
        if part.is_empty() {
            continue;
        }
        let permission =
            permission_from(part).ok_or_else(|| format!("unknown permission {part}"))?;
        if !permissions.contains(&permission) {
            permissions.push(permission);
        }
    }
    Ok(Manifest {
        id: field("id").to_string(),
        name: field("name").to_string(),
        version: field("version").to_string(),
        api,
        permissions,
        entry: field("entry").to_string(),
    })
}

/// Permission for a label or identifier, ignoring case and separators.
fn permission_from(text: &str) -> Option<crate::extsdk::Permission> {
    let key = |value: &str| {
        value
            .chars()
            .filter(|ch| ch.is_ascii_alphanumeric())
            .map(|ch| ch.to_ascii_lowercase())
            .collect::<String>()
    };
    let wanted = key(text);
    crate::extsdk::Permission::ALL
        .into_iter()
        .find(|permission| key(permission.label()) == wanted)
}

/// Name of the type enclosing a character offset, from the nearest
/// declaration above it.
fn enclosing_type_at(text: &str, caret: usize) -> Option<String> {
    let (line, _) = line_col_at(text, caret);
    let lines: Vec<&str> = text.lines().take(line).collect();
    for line in lines.into_iter().rev() {
        for keyword in ["class ", "interface ", "object ", "enum ", "record "] {
            if let Some(position) = line.find(keyword) {
                let rest = &line[position + keyword.len()..];
                let name: String = rest
                    .chars()
                    .take_while(|c| c.is_alphanumeric() || *c == '_')
                    .collect();
                if !name.is_empty() {
                    return Some(name);
                }
            }
        }
    }
    None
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
    RunningDevices,
    Preview,
    TestResults,
    Logcat,
}

/// A text transformation from the editor's line commands.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum LineOperation {
    Sort,
    RemoveDuplicates,
    TrimWhitespace,
    ToggleLineEndings,
    TabsToSpaces,
    SpacesToTabs,
    Wrap,
    Unwrap,
    AlignAssignments,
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
    // A second window gets its own settings file (RS-010): the launcher sets
    // RUSTSTUDIO_WORKSPACE so two windows never overwrite each other's state.
    if let Ok(path) = std::env::var(crate::multiwindow::WORKSPACE_ENV) {
        return Some(PathBuf::from(path));
    }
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

/// Tool-window layout restored together with a project's tabs.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub struct SavedLayout {
    /// Project or Android view of the project tree.
    pub project_view: ProjectView,
    /// Whether the Build tool window was open.
    pub show_build: bool,
}

impl ProjectView {
    /// Stable name used in the workspace settings file.
    pub fn name(self) -> &'static str {
        match self {
            ProjectView::Project => "project",
            ProjectView::Android => "android",
        }
    }

    /// Parse a saved name; unknown names fall back to the filesystem view.
    pub fn from_name(name: &str) -> ProjectView {
        match name {
            "android" => ProjectView::Android,
            _ => ProjectView::Project,
        }
    }
}

/// JSON entry for one project's layout.
fn layout_entry(project_view: ProjectView, show_build: bool) -> serde_json::Value {
    serde_json::json!({
        "project_view": project_view.name(),
        "show_build": show_build,
    })
}

/// Read one project's layout entry, tolerating older or partial files.
fn layout_from(value: &serde_json::Value) -> Option<SavedLayout> {
    let entry = value.as_object()?;
    let project_view = entry
        .get("project_view")
        .and_then(|v| v.as_str())
        .map(ProjectView::from_name)
        .unwrap_or_default();
    let show_build = entry
        .get("show_build")
        .and_then(|v| v.as_bool())
        .unwrap_or(false);
    Some(SavedLayout {
        project_view,
        show_build,
    })
}

/// Persist this project's tool-window layout for the next launch.
fn remember_project_layout(project: &Path, layout: SavedLayout) {
    let mut value = settings_json();
    if !value.is_object() {
        value = serde_json::json!({});
    }
    let mut layouts: HashMap<String, serde_json::Value> = HashMap::new();
    if let Some(map) = value.get("layout").and_then(|v| v.as_object()).cloned() {
        for (key, entry) in map {
            layouts.insert(key, entry);
        }
    }
    layouts.insert(
        project.display().to_string(),
        layout_entry(layout.project_view, layout.show_build),
    );
    value["layout"] = serde_json::json!(layouts);
    write_settings(&value);
}

/// Layout saved for this project in an earlier session.
fn saved_layout(project: &Path) -> Option<SavedLayout> {
    let text = fs::read_to_string(settings_path()?).ok()?;
    let value = serde_json::from_str::<serde_json::Value>(&text).ok()?;
    layout_from(value.get("layout")?.get(project.display().to_string())?)
}

fn saved_last_file(project: &Path) -> Option<PathBuf> {    let map = load_settings();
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

/// Folder exclusions saved for this project in an earlier session.
fn saved_excluded_folders(project: &Path) -> Vec<String> {
    settings_json()
        .get("excluded_folders")
        .and_then(|value| value.get(project.display().to_string()))
        .and_then(|value| value.as_array())
        .map(|items| {
            items
                .iter()
                .filter_map(|item| item.as_str().map(str::to_string))
                .collect()
        })
        .unwrap_or_default()
}

/// Persist this project's folder exclusions.
fn remember_excluded_folders(project: &Path, folders: &[String]) {
    let mut value = settings_json();
    if !value.is_object() {
        value = serde_json::json!({});
    }
    let mut all: HashMap<String, serde_json::Value> = HashMap::new();
    if let Some(map) = value.get("excluded_folders").and_then(|v| v.as_object()).cloned() {
        for (key, entry) in map {
            all.insert(key, entry);
        }
    }
    all.insert(project.display().to_string(), serde_json::json!(folders));
    value["excluded_folders"] = serde_json::json!(all);
    write_settings(&value);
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

/// What a variant switch asked the Kotlin language server to do.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum LspRefresh {
    /// No server was running; the configuration applies on its next start.
    Queued(crate::kotlin_lsp::AnalysisConfig),
    /// The running server received `workspace/didChangeConfiguration`.
    Sent(crate::kotlin_lsp::AnalysisConfig),
    /// The server could not take the change and was dropped; the next Kotlin
    /// file starts a fresh server with the new variant.
    Restart(crate::kotlin_lsp::AnalysisConfig),
}

/// Pointer phase forwarded from the embedded mirror surface.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum MirrorPointerPhase {
    Down,
    Move,
    Up,
}

/// Scope of one inspection run.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum InspectionScope {
    ActiveFile,
    Project,
}

/// One inspection finding with its source location.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct InspectionHit {
    pub rule: String,
    pub path: String,
    pub line: usize,
    pub message: String,
    pub severity: String,
}

/// Boxed JDWP transport, so Studio can hold one concrete client type.
/// The field is `pub(crate)` so `studio_debug` can construct the wrapper.
pub struct SessionTransport(pub(crate) Box<dyn crate::debugger_client::Transport>);

impl crate::debugger_client::Transport for SessionTransport {
    fn send(&mut self, bytes: &[u8]) -> Result<(), String> {
        self.0.send(bytes)
    }

    fn recv(&mut self) -> Result<Vec<u8>, String> {
        self.0.recv()
    }
}

/// Memory and worker usage for the Monitor UI.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct ResourceUsage {
    pub ide_private_bytes: u64,
    pub ide_working_set_bytes: u64,
    pub helper_processes: usize,
    pub helper_working_set_bytes: u64,
}

pub struct Studio {
    pub project: Option<PathBuf>,
    /// Projects opened before, most recent first (Welcome screen).
    pub recent_projects: Vec<PathBuf>,
    /// Folder exclusions for file search and symbol scans, per project.
    pub excluded_folders: Vec<String>,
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
    /// Tab index kept by the Close Others prompt, when it is open.
    pub close_others_prompt: Option<usize>,
    /// Open New Project wizard, if any.
    pub new_project: Option<crate::newproject::NewProjectWizard>,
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
    /// Exact tag filter for the structured logcat view.
    pub logcat_tag: String,
    pub logcat_level: crate::adb::LogLevel,
    pub logcat_error: Option<String>,
    /// `adb shell ps` text for the selected device, empty when unavailable.
    pub logcat_ps_output: String,
    /// Pausing keeps incoming lines out of the view.
    pub logcat_paused: bool,
    /// Bumped by Clear; lines from an older generation are rejected.
    pub logcat_generation: u64,
    /// Find in file.
    pub find: FindState,
    /// Project-wide search dialog and its in-flight worker.
    pub find_in_files: crate::findinfiles::FindInFilesState,
    /// Checked rows of the Replace in Files preview, in preview order.
    pub find_in_files_checked: Vec<bool>,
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
    /// Type Hierarchy popup (Ctrl+H): the starting type, its tree and the
    /// declarations the tree was built from (for jump-to-source).
    pub type_hierarchy_open: bool,
    pub type_hierarchy_name: String,
    pub type_hierarchy_nodes: Vec<crate::typehierarchy::Node>,
    pub type_hierarchy_decls: Vec<crate::typehierarchy::TypeDecl>,
    /// Call Hierarchy popup (Ctrl+Alt+C): the starting function, its caller or
    /// callee tree and the call sites the tree was built from.
    pub call_hierarchy_open: bool,
    pub call_hierarchy_name: String,
    pub call_hierarchy_show_callers: bool,
    pub call_hierarchy_nodes: Vec<crate::callhierarchy::Node>,
    pub call_hierarchy_sites: Vec<crate::callhierarchy::CallSite>,
    /// Project Intelligence popup (Ctrl+Alt+P): grouped project map.
    pub project_intel_open: bool,
    pub project_intel_query: String,
    pub project_intel_items: Vec<crate::projectintel::Item>,
    pub project_intel_collapsed: HashSet<crate::projectintel::Group>,
    pub project_intel_selected: usize,
    /// Change Impact popup (Ctrl+Alt+I).
    pub impact_open: bool,
    pub impact: Option<crate::impact::Impact>,
    pub impact_selected: usize,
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
    /// Incremental syntax-highlight tokens for the active buffer, shared with
    /// the editor layouter without copying the token list every frame.
    pub highlight_tokens: std::sync::Arc<Vec<String>>,
    highlight_text: String,
    highlight_path: Option<PathBuf>,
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
    sync_rx: Option<Receiver<(u64, Result<crate::sync::SyncReport, String>)>>,
    /// Bumped whenever a sync is started or canceled; stale results are dropped.
    sync_generation: u64,
    /// Declared dependency edges of the last successful sync.
    pub sync_dependencies: Vec<crate::sync::Dependency>,
    /// Optional Kotlin LSP: IntelliJ language intelligence without the IDE
    /// shell. Opt-in through RUSTUDIO_KOTLIN_LSP.
    pub lsp: Option<crate::lsp::LspClient>,
    pub lsp_enabled: bool,
    pub lsp_error: Option<String>,
    /// Text last sent to the language server, per document.
    lsp_sent: HashMap<PathBuf, String>,
    /// Local inspection diagnostics per document, refreshed on every change.
    local_diagnostics: HashMap<PathBuf, Vec<crate::lsp::Diagnostic>>,
    /// Project inspection runner: hits, grouped pairs and the active profile.
    pub inspection_hits: Vec<InspectionHit>,
    pub inspection_findings: Vec<(String, String)>,
    pub inspection_profile: crate::inspectionrun::Profile,
    /// Session bridge: snapshot directory and the in-memory token.
    pub session_dir: Option<PathBuf>,
    pub session_token: String,
    session_snapshot_revision: u64,
    /// Variant analysis last handed to the Kotlin server, or queued for its
    /// next start. Compared on every variant switch so an unchanged variant
    /// never re-sends the configuration.
    lsp_analysis: Option<crate::kotlin_lsp::AnalysisConfig>,
    /// What the last variant switch asked the Kotlin server to do.
    lsp_last_refresh: Option<LspRefresh>,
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
    /// Local History revisions of the active file.
    pub local_history: Vec<HistoryEntry>,
    pub local_history_open: bool,
    local_history_root: Option<PathBuf>,
    /// Go to Line dialog (Ctrl+G).
    pub goto_line_open: bool,
    pub goto_line_query: String,
    pub goto_line_focus: bool,
    /// Convert-selection dialog.
    pub convert_open: bool,
    /// Emoji picker.
    pub emojis_open: bool,
    pub emoji_query: String,
    /// Filter Lines dialog.
    pub line_filter_open: bool,
    pub line_filter_query: String,
    /// JSON path query dialog.
    pub json_path_open: bool,
    pub json_path_query: String,
    pub json_path_result: String,
    /// Color picker dialog.
    pub color_picker_open: bool,
    pub color_hex: String,
    /// Find Action palette (Ctrl+Shift+A).
    pub command_palette_open: bool,
    pub command_palette_query: String,
    pub command_palette_focus: bool,
    /// Merged symbol index for Search Everywhere.
    search_index: Option<crate::project_index::ProjectIndex>,
    /// Go to Implementation results awaiting a choice (Ctrl+Alt+B).
    impl_sites: Vec<crate::implementations::ImplSite>,
    pub impl_open: bool,
    /// Quick Definition popup content (Ctrl+Shift+I).
    pub definition_preview: Option<crate::definition_preview::Preview>,
    pub definition_preview_open: bool,
    /// Change Signature dialog (Ctrl+F6).
    pub change_signature_open: bool,
    pub change_signature_method: String,
    pub change_signature_index: usize,
    pub change_signature_param: String,
    pub change_signature_preview: Vec<crate::signaturechange::CallPreview>,
    /// The declaration the preview was computed against: (path, line, header).
    change_signature_declaration: Option<(String, usize, String)>,
    change_signature_change: Option<crate::signaturechange::Change>,
    /// Move Class dialog (F6).
    pub move_class_open: bool,
    pub move_class_type: String,
    pub move_class_target: String,
    pub move_class_plan: Option<crate::moveclass::MovePlan>,
    /// Extract Method dialog (Ctrl+Alt+M).
    pub extract_method_open: bool,
    pub extract_method_name: String,
    /// Inline Variable dialog (Ctrl+Alt+N).
    pub inline_var_open: bool,
    pub inline_var_name: String,
    /// Introduce Variable dialog (Ctrl+Alt+V).
    pub introduce_var_open: bool,
    pub introduce_var_name: String,
    /// Safe Delete results (Alt+Delete).
    pub safe_delete_open: bool,
    pub safe_delete_symbol: String,
    pub safe_delete_usages: Vec<crate::safedelete::Usage>,
    /// Coverage of the last usage scan; set when deletion is blocked.
    pub safe_delete_scan: Option<crate::safedelete::ScanResult>,
    /// Declaring file of `safe_delete_symbol`, for a forced delete.
    pub safe_delete_path: Option<PathBuf>,
    /// Generate Overrides (Ctrl+O) and Implement Methods (Ctrl+I).
    pub generate_overrides_open: bool,
    pub generate_overrides_members: Vec<crate::generateoverrides::InheritedMember>,
    pub generate_overrides_selected: Vec<bool>,
    pub implement_members_open: bool,
    pub implement_members_members: Vec<crate::implementmembers::Member>,
    pub implement_members_selected: Vec<bool>,
    /// Problems that stopped the last Implement Methods generation.
    pub implement_members_problems: Vec<String>,
    /// Generate Getters and Setters dialog.
    pub getters_setters_open: bool,
    pub getters_setters_fields: Vec<crate::getterssetters::Field>,
    pub getters_setters_selected: Vec<bool>,
    /// Auto Import prompt.
    pub auto_import_open: bool,
    pub auto_import_symbol: String,
    pub auto_import_candidates: Vec<crate::autoimport::Candidate>,
    /// Request `--offline` for Gradle invocations.
    pub gradle_offline: bool,
    /// The next run should rerun every Gradle task (Rebuild).
    pub force_rebuild: bool,
    /// What the last run attempt used, for Rerun. `None` until one starts.
    pub last_run: Option<LastRun>,
    /// Gradle JDK selector window.
    pub gradle_jdk_open: bool,
    pub gradle_jdk_choice: Option<crate::gradlejdk::JdkChoice>,
    pub gradle_jdk_wrapper: Option<String>,
    /// Installations the selector offers for the current choice.
    pub gradle_jdk_options: Vec<crate::gradlejdk::JdkOption>,
    /// Selected installation path; empty means "clear the pin".
    pub gradle_jdk_chosen: String,
    /// Build Analyzer window.
    pub build_analyzer_open: bool,
    pub build_analyzer_tasks: Vec<crate::buildanalyzer::TaskTiming>,
    /// Source Roots window: handwritten vs generated directories.
    pub source_roots_open: bool,
    pub source_roots: Vec<crate::sourceroots::SourceRoot>,
    /// Composite Builds window.
    pub composite_builds_open: bool,
    /// AGP Upgrade Assistant window.
    pub agp_upgrade_open: bool,
    pub agp_current: Option<(String, usize, crate::agpupgrade::AgpVersion)>,
    pub agp_plan: Vec<crate::agpupgrade::Edit>,
    /// Per-plan-row checkbox state; defaults to every edit selected.
    pub agp_upgrade_selected: Vec<bool>,
    pub agp_note: String,
    /// Add Library Dependency dialog.
    pub add_dependency_open: bool,
    pub add_dependency_coordinate: String,
    pub add_dependency_configuration: String,
    pub add_dependency_edit: Option<crate::adddependency::Edit>,
    /// Task Output window: the failed task's log, isolated.
    pub task_output_open: bool,
    /// Render failures collected from the last run log.
    pub render_failures_open: bool,
    pub render_failures: Vec<crate::renderfailure::RenderFailure>,
    /// Compose preview targets and animations.
    pub compose_preview_open: bool,
    pub compose_targets: Vec<crate::composepreview::PreviewTarget>,
    pub compose_selected: Option<usize>,
    pub compose_states: Vec<crate::composeinteract::StateSnapshot>,
    pub compose_states_initial: Vec<crate::composeinteract::StateSnapshot>,
    /// Recompositions delivered to the live preview composition.
    pub compose_recompositions: u32,
    pub compose_samples: Vec<String>,
    /// Expanded `@PreviewParameter` cases for the selected target.
    pub compose_cases: Vec<crate::previewparams::PreviewCase>,
    /// Group filter for the preview list.
    pub compose_group: String,
    /// Theme background resolved for the selected preview's theme.
    pub compose_theme_background: Option<String>,
    /// Full render request (mode, size, night-resolved resources) for the
    /// selected preview target.
    pub compose_render_request: Option<crate::composepreview::RenderRequest>,
    /// `key=value` strings resolved for the selected preview's locale.
    pub compose_strings: Vec<String>,
    /// Text layout estimate at the selected preview's font scale.
    pub compose_layout: String,
    /// Compiler errors and whether the preview was refreshed after them.
    pub compile_state: crate::refreshaftererror::CompileState,
    pub compose_animations_open: bool,
    pub compose_animations: Vec<crate::composeanim::Animation>,
    /// Live Edit patch preview.
    pub live_edit_open: bool,
    /// Planned adb commands for the current Live Edit diff.
    pub live_edit_commands: Vec<String>,
    /// Why the diff cannot be live-edited, when it cannot.
    pub live_edit_error: Option<String>,
    /// Commit history with changed files and refs, from `git log`.
    pub git_history_entries: Vec<crate::gitlog::CommitEntry>,
    /// Workspace time travel: bounded checkpoints and the last preview.
    pub checkpoint_store: crate::checkpoint::Store,
    pub checkpoint_preview: Vec<crate::checkpoint::Preview>,
    /// Resource mode and its derived policy.
    pub performance_mode: crate::perfmode::Mode,
    pub performance_settings: crate::perfmode::Settings,
    /// Background services paused by the mode or the user.
    pub suspended_services: Vec<crate::perfmode::Service>,
    /// Extension SDK host (installed plugins, grants, lifecycle).
    pub extension_host: crate::extsdk::Host,
    /// Selected extension row.
    pub extension_selected: usize,
    /// UI Check results for the active layout.
    pub ui_check_open: bool,
    pub ui_check_issues: Vec<crate::uicheck::Issue>,
    pub ui_check_summary: String,
    /// Recomposition inspection from the last run log.
    pub recomposition_open: bool,
    pub recompositions: Vec<crate::recomposition::Recomposition>,
    /// Live-tree rows with per-node counters, in tree order.
    pub recomposition_rows: Vec<crate::recomposition::TreeRow>,
    pub recomposition_summary: String,
    /// Run Preview deployment plan.
    pub preview_run_open: bool,
    pub preview_run_plan: Option<crate::runpreview::PreviewRun>,
    /// Device Tools window: remote devices, snapshots, routes, postures,
    /// system images.
    pub device_tools_open: bool,
    pub remote_provider: String,
    pub remote_model: String,
    pub remote_ticket: String,
    pub remote_devices: Vec<crate::remotedevice::RemoteDevice>,
    /// Authenticated provider session behind the reservations.
    pub remote_session: crate::remotedevice::Session,
    pub snapshot_avd: String,
    pub snapshot_output: String,
    pub snapshots: Vec<crate::emulatorsnapshot::Snapshot>,
    pub snapshot_name: String,
    /// Visible outcome of the last snapshot save or restore.
    pub snapshot_result: Option<crate::emulatorsnapshot::SnapshotResult>,
    pub location_route_text: String,
    pub location_route_points: Vec<crate::locationroute::GeoPoint>,
    /// Paced replay of the loaded route, once it is started.
    pub location_replay: Option<crate::locationroute::Replay>,
    pub posture_name: String,
    pub image_listing: String,
    pub system_images: Vec<crate::imagefilter::SystemImage>,
    /// Battery simulation and session recording controls.
    pub battery_level: u32,
    /// Guest battery state captured by the last verified simulation.
    pub battery_captured: Option<crate::batterycontrol::Snapshot>,
    pub battery_error: Option<String>,
    pub record_bitrate: String,
    pub record_time_limit: u32,
    /// Recording workflow: live session, last phase, saved file and error.
    pub record_session: Option<crate::sessionrecord::Session>,
    pub record_phase: crate::sessionrecord::Phase,
    pub record_saved_path: Option<String>,
    pub record_error: Option<String>,
    pub rotation_name: String,
    pub avd_name: String,
    pub avd_new_name: String,
    /// Deployment helpers: deep link, split install.
    pub deep_link_uri: String,
    pub deep_link_delivery: Option<crate::deeplink::Delivery>,
    pub deep_link_check: Option<crate::deeplink::DeliveryCheck>,
    pub split_metadata: String,
    pub split_abi: String,
    pub split_density: String,
    pub split_language: String,
    pub launch_activity_name: String,
    pub launch_plan: Option<crate::launchactivity::LaunchPlan>,
    pub deploy_only_result: Option<crate::deployonly::Deployed>,
    pub multi_device_outcomes: Vec<crate::multidevice::Outcome>,
    pub prelaunch_tasks: Vec<crate::prelaunch::BeforeLaunchTask>,
    pub prelaunch_chosen: Vec<String>,
    pub prelaunch_gate: Option<crate::prelaunch::Gate>,
    /// Built Artifact locator.
    pub artifact_open: bool,
    pub artifacts: Vec<crate::builtartifact::Artifact>,
    /// Resource Browser window.
    pub resource_browser_open: bool,
    pub browser_resources: Vec<crate::resourcebrowser::Resource>,
    /// Rename Resource dialog.
    pub res_rename_open: bool,
    pub res_rename_kind: String,
    pub res_rename_old: String,
    pub res_rename_new: String,
    pub res_rename_refs: Vec<crate::resrename::Reference>,
    pub res_rename_plan: Vec<crate::resrename::Edit>,
    /// Merged Manifest window.
    pub manifest_merge_open: bool,
    pub merged_manifest: Option<crate::manifestmerge::Element>,
    pub manifest_conflicts: Vec<(String, Vec<String>)>,
    /// Every merged permission with its merge-input origin.
    pub manifest_permissions: Vec<crate::manifestinfo::PermissionSource>,
    /// Vector Asset Studio dialog.
    pub vector_asset_open: bool,
    pub vector_asset_name: String,
    pub vector_asset_svg: String,
    /// Translations editor.
    pub translations_open: bool,
    pub translation_table: Vec<crate::translations::KeyRow>,
    pub translation_files: Vec<(String, String)>,
    /// Locale filter for the translations table.
    pub translation_filter: String,
    /// Launcher Icon generator.
    pub launcher_icon_open: bool,
    pub launcher_icon_foreground: String,
    pub launcher_icon_background: String,
    pub launcher_icon_color: String,
    pub launcher_icon_round: bool,
    /// New Resource dialog: file, values entry or qualified directory.
    pub res_create_open: bool,
    pub res_create_mode: String,
    pub res_create_dir: String,
    pub res_create_name: String,
    pub res_create_extension: String,
    pub res_create_kind: String,
    pub res_create_value: String,
    pub res_create_qualifiers: String,
    /// Extract String Resource dialog.
    pub extract_string_open: bool,
    pub extract_string_key: String,
    /// Guidelines and Barriers dialog.
    pub guidelines_open: bool,
    pub guidelines: Vec<crate::guidelines::Guideline>,
    pub guideline_id: String,
    pub guideline_orientation: String,
    pub guideline_position: String,
    /// Widget palette search.
    pub widget_palette_open: bool,
    pub widget_palette_query: String,
    /// Live template chooser (Ctrl+J).
    pub templates_open: bool,
    pub templates_query: String,
    /// Linked-editing session for the live template just inserted.
    pub live_template: Option<crate::livetemplates::Session>,
    /// Interactive terminal in the Build window.
    pub terminal: Option<crate::terminal::Terminal>,
    pub terminal_input: String,
    pub terminal_focus: bool,
    /// Up/Down recall of commands typed in the Terminal tab.
    pub terminal_history: crate::terminalhistory::TerminalHistory,
    /// Recently visited file/line pairs (Ctrl+Shift+E).
    pub recent_locations: crate::recent_locations::RecentLocations,
    pub recent_locations_open: bool,
    /// Tabs closed this session, for Ctrl+Shift+T.
    closed_tabs: crate::reopen::ClosedTabs,
    /// Edit locations for Go to Last Edit (Ctrl+Shift+Backspace).
    last_edits: crate::lastedits::LastEdits,
    /// Numbered bookmarks (Ctrl+Shift+digit sets, Ctrl+digit jumps).
    numbered_bookmarks: crate::numberedbookmarks::NumberedBookmarks,
    /// New File (Alt+Insert) and delete (Alt+Delete) dialogs.
    pub new_file_open: bool,
    pub new_file_query: String,
    pub new_file_focus: bool,
    pub delete_file_open: bool,
    /// New Module wizard (RS-005).
    pub new_module_open: bool,
    pub new_module_name: String,
    pub new_module_namespace: String,
    pub new_module_min_sdk: u32,
    pub new_module_error: Option<String>,
    /// Surround With dialog (Ctrl+Alt+T).
    pub surround_open: bool,
    pub surround_index: usize,
    /// Unified diff opened from Local History.
    pub diff_view: Option<DiffView>,
    /// Local Go to Class index and dialog (Ctrl+N).
    pub symbol_index: Vec<crate::symbolindex::Declaration>,
    pub symbol_index_scanned: bool,
    /// True when a built index went stale; distinguishes it from never-built.
    pub symbol_index_invalidated: bool,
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
    /// Raw JaCoCo XML, kept for per-line gutter coverage.
    pub coverage_xml: Option<String>,
    /// Document revisions when the report was loaded. A buffer edited since
    /// then no longer matches the report, so its gutter is suppressed.
    pub coverage_versions: Vec<(PathBuf, u64)>,
    /// Custom file templates and the fields of the create dialog.
    pub file_templates: Vec<crate::filetemplate::Template>,
    pub file_template_name: String,
    pub file_template_package: String,
    pub file_template_class: String,
    pub file_template_values: Vec<(String, String)>,
    /// Streamed output of the last generic Gradle task.
    pub gradle_run_output: String,
    /// Why the last rotation could not be verified.
    pub rotation_error: Option<String>,
    /// Layout editor: Code/Split/Design, the shared selection and the
    /// attribute panel's edit buffers.
    pub layout_mode: LayoutMode,
    /// Light editor theme (RS-017); dark is the default.
    pub editor_light_theme: bool,
    /// Set when the theme changed, so the GUI restyles exactly once.
    pub theme_dirty: bool,
    pub layout_editor: crate::layout_editor::EditorState,
    pub layout_attr_text: String,
    pub layout_attr_padding: String,
    pub layout_attr_orientation: String,
    pub layout_attr_id: String,
    pub layout_attr_margin: String,
    pub layout_attr_width: String,
    pub layout_attr_height: String,
    /// Source snapshots of applied attribute edits, newest last, for grouped undo.
    pub layout_edit_history: Vec<(String, String)>,
    /// Document the history belongs to; switching files starts a new run.
    layout_edit_history_doc: Option<PathBuf>,
    /// Preview configuration for the design panel.
    pub preview_device: String,
    pub preview_orientation: crate::previewrotate::Orientation,
    pub preview_theme: String,
    /// Night-mode override for theme resolution.
    pub preview_night: bool,
    /// Java debugger state (breakpoints, threads, frames, variables).
    pub debug: crate::debugger::DebugSession,
    /// Live JDWP client kept after attach; `None` when detached.
    /// `pub(crate)` so the debugger methods in `studio_debug` can reach it.
    pub(crate) debug_client: Option<crate::debugger_client::DebuggerClient<SessionTransport>>,
    /// Debuggee pid and the adb forward owned until detach.
    pub(crate) debug_process: Option<u32>,
    pub(crate) debug_forward: Option<(PathBuf, String, u16)>,
    /// Next JDWP request id this Studio will use.
    pub(crate) debug_request_id: u32,
    /// Binary file shown as a hex dump instead of an editor tab.
    pub hex_view: Option<(PathBuf, String)>,
    /// On-disk stamps of open tabs, to notice outside edits.
    disk_stamps: HashMap<PathBuf, crate::filewatch::FileStamp>,
    /// Last project-wide file snapshot, for external create/remove/rename.
    project_stamps: Vec<crate::filewatch::TreeEntry>,
    /// When the project tree was last polled; throttles the metadata walk.
    project_poll_at: Option<std::time::Instant>,
    /// Markdown preview window.
    pub markdown_preview_open: bool,
    /// Editor settings (Settings dialog) and the clipboard ring.
    pub editor_settings: crate::editorsettings::EditorSettings,
    /// Editable keymap shown in the Settings dialog.
    pub keymap: crate::keymap::Keymap,
    pub keymap_edit_action: String,
    pub keymap_edit_chord: String,
    pub settings_open: bool,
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
    /// Generic Gradle task run: any task, streamed into the banner, and it
    /// never deploys an APK.
    gradle_run_rx: Option<Receiver<(Result<String, String>, String)>>,
    /// PID of the running generic Gradle task, so Cancel can stop it.
    gradle_run_pid: Option<u32>,
    /// VCS panel.
    pub git_files: Vec<crate::gitparse::GitFile>,
    pub git_error: Option<String>,
    git_rx: Option<Receiver<Result<Vec<crate::gitparse::GitFile>, String>>>,
    /// Branch list and recent commits in the VCS panel.
    pub git_branches: Vec<crate::branchlist::Branch>,
    pub git_commits: Vec<crate::gitlog::Commit>,
    branch_rx: Option<Receiver<Result<Vec<crate::branchlist::Branch>, String>>>,
    log_rx: Option<Receiver<Result<Vec<crate::gitlog::Commit>, String>>>,
    /// Per-file revision history (RS-316).
    pub file_history_open: bool,
    pub file_history_title: String,
    pub file_history_commits: Vec<crate::gitlog::Commit>,
    file_history_rx: Option<Receiver<Result<Vec<crate::gitlog::Commit>, String>>>,
    /// CODEOWNERS rules for the open project.
    codeowners: Vec<crate::codeowners::Rule>,
    /// APK Analyzer window.
    pub apk_path: Option<PathBuf>,
    pub apk_entries: Vec<crate::apkentries::ApkEntry>,
    pub apk_analyzer_open: bool,
    /// Test Results panel, loaded from JUnit XML reports.
    pub test_suites: Vec<crate::testreport::TestSuite>,
    pub test_results_error: Option<String>,
    /// Build start used to reject stale reports; 0 auto-detects from mtimes.
    pub test_build_started: u64,
    /// Gradle dependency list window.
    pub dependency_lines: Vec<String>,
    pub dependencies_open: bool,
    dependencies_rx: Option<Receiver<Result<Vec<String>, String>>>,
    /// Device Manager tool window.
    pub device_manager_open: bool,
    pub device_manager_filter: String,
    pub device_infos: Vec<crate::devices::DeviceInfo>,
    pub device_manager_error: Option<String>,
    pub sdk_location: Option<crate::sdk::SdkLocation>,
    pub sdk_error: Option<String>,
    /// Requested SDK package and the plan the Device Manager shows.
    pub sdk_install_package: String,
    pub sdk_install_version: Option<String>,
    pub sdk_install_plan: Option<crate::sdk::InstallPlan>,
    /// AVDs installed in the SDK.
    pub avd_names: Vec<String>,
    /// Emulator launches owned by this session, with their processes.
    emulator_processes: Vec<(crate::emulator::EmulatorLaunch, Child)>,
    /// Throttle for boot polling.
    emulator_checked: Option<std::time::Instant>,
    /// Bounded boot wait running off the UI thread.
    boot_wait_rx: Option<Receiver<(String, crate::emulator::BootOutcome)>>,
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
    /// Painted mirror size in pixels and the device screen it shows.
    pub mirror_view: (f32, f32),
    pub mirror_device: (u32, u32),
    /// Start of the current drag, for the swipe sent on release.
    mirror_drag_from: Option<(u32, u32)>,
    mirror_drag_started: Option<std::time::Instant>,
    /// Running APK share server and what it is serving.
    share_server: Option<crate::apkshare::ShareServer>,
    pub share_info: Option<ShareInfo>,
    /// Create Virtual Device wizard.
    pub avd_wizard_open: bool,
    pub avd_wizard_name: String,
    pub avd_wizard_ram: u32,
    pub avd_wizard_cores: u32,
    pub avd_wizard_images: Vec<crate::avd::SystemImage>,
    /// API/ABI filters for the system-image list (`host` is accepted).
    pub avd_wizard_api: String,
    pub avd_wizard_abi: String,
    pub avd_wizard_image: usize,
    pub avd_wizard_profiles: Vec<crate::avd::HardwareProfile>,
    pub avd_wizard_profile: usize,
    pub avd_wizard_error: Option<String>,
    /// Destructive AVD data wipe: target name, typed confirmation, last outcome.
    pub avd_wipe_name: String,
    pub avd_wipe_typed: String,
    pub avd_wipe_outcome: Option<crate::avdwipe::WipeOutcome>,
    /// AVD home directory (injectable so tests never write the real one).
    avd_home: PathBuf,
}

/// Source files for a usage scan, plus what could not be read into it.
#[derive(Default)]
struct ProjectScanFiles {
    readable: Vec<(String, String)>,
    /// Files that exist but could not be read as UTF-8 text.
    unreadable: Vec<String>,
    /// Files skipped because of the size limit, with their byte length.
    oversized: Vec<(String, usize)>,
}

impl Studio {
    pub fn new(cli: PathBuf) -> Self {
        let (project_width, build_height) = load_ui_sizes();
        Self {
            project: None,
            recent_projects: load_recent_projects(),
            excluded_folders: Vec::new(),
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
            close_others_prompt: None,
            new_project: None,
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
            devices: Vec::new(),
            devices_loaded: false,
            device_error: None,
            selected_device: None,
            logcat: None,
            logcat_serial: None,
            logcat_log: LogBuffer::new(),
            logcat_filter: String::new(),
            logcat_tag: String::new(),
            logcat_level: crate::adb::LogLevel::default(),
            logcat_error: None,
            logcat_ps_output: String::new(),
            logcat_paused: false,
            logcat_generation: 0,
            find: FindState::default(),
            find_in_files: crate::findinfiles::FindInFilesState::default(),
            find_in_files_checked: Vec::new(),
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
            type_hierarchy_open: false,
            type_hierarchy_name: String::new(),
            type_hierarchy_nodes: Vec::new(),
            type_hierarchy_decls: Vec::new(),
            call_hierarchy_open: false,
            call_hierarchy_name: String::new(),
            call_hierarchy_show_callers: true,
            call_hierarchy_nodes: Vec::new(),
            call_hierarchy_sites: Vec::new(),
            project_intel_open: false,
            project_intel_query: String::new(),
            project_intel_items: Vec::new(),
            project_intel_collapsed: HashSet::new(),
            project_intel_selected: 0,
            impact_open: false,
            impact: None,
            impact_selected: 0,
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
            highlight_tokens: std::sync::Arc::new(Vec::new()),
            highlight_text: String::new(),
            highlight_path: None,
            goto: None,
            project_width,
            build_height,
            structure_height: 240.0,
            restore_session: true,
            welcome_more_actions: false,
            sync: SyncState::Never,
            sync_rx: None,
            sync_generation: 0,
            sync_dependencies: Vec::new(),
            lsp: None,
            lsp_enabled: crate::kotlin_lsp::enabled(),
            lsp_error: None,
            lsp_sent: HashMap::new(),
            local_diagnostics: HashMap::new(),
            inspection_hits: Vec::new(),
            inspection_findings: Vec::new(),
            inspection_profile: crate::inspectionrun::parse_profile(
                "[profile]\nname = Default\n",
            ),
            session_dir: None,
            session_token: String::new(),
            session_snapshot_revision: 0,
            lsp_analysis: None,
            lsp_last_refresh: None,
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
            local_history: Vec::new(),
            local_history_open: false,
            local_history_root: default_history_root(),
            goto_line_open: false,
            goto_line_query: String::new(),
            goto_line_focus: false,
            convert_open: false,
            emojis_open: false,
            emoji_query: String::new(),
            line_filter_open: false,
            line_filter_query: String::new(),
            json_path_open: false,
            json_path_query: String::new(),
            json_path_result: String::new(),
            color_picker_open: false,
            color_hex: "#589DF6".to_string(),
            command_palette_open: false,
            command_palette_query: String::new(),
            command_palette_focus: false,
            search_index: None,
            impl_sites: Vec::new(),
            impl_open: false,
            definition_preview: None,
            definition_preview_open: false,
            change_signature_open: false,
            change_signature_method: String::new(),
            change_signature_index: 0,
            change_signature_param: String::new(),
            change_signature_preview: Vec::new(),
            change_signature_declaration: None,
            change_signature_change: None,
            move_class_open: false,
            move_class_type: String::new(),
            move_class_target: String::new(),
            move_class_plan: None,
            extract_method_open: false,
            extract_method_name: String::new(),
            inline_var_open: false,
            inline_var_name: String::new(),
            introduce_var_open: false,
            introduce_var_name: String::new(),
            safe_delete_open: false,
            safe_delete_symbol: String::new(),
            safe_delete_usages: Vec::new(),
            safe_delete_scan: None,
            safe_delete_path: None,
            generate_overrides_open: false,
            generate_overrides_members: Vec::new(),
            generate_overrides_selected: Vec::new(),
            implement_members_open: false,
            implement_members_members: Vec::new(),
            implement_members_selected: Vec::new(),
            implement_members_problems: Vec::new(),
            getters_setters_open: false,
            getters_setters_fields: Vec::new(),
            getters_setters_selected: Vec::new(),
            auto_import_open: false,
            auto_import_symbol: String::new(),
            auto_import_candidates: Vec::new(),
            gradle_offline: false,
            force_rebuild: false,
            last_run: None,
            gradle_jdk_open: false,
            gradle_jdk_choice: None,
            gradle_jdk_wrapper: None,
            gradle_jdk_options: Vec::new(),
            gradle_jdk_chosen: String::new(),
            build_analyzer_open: false,
            build_analyzer_tasks: Vec::new(),
            source_roots_open: false,
            source_roots: Vec::new(),
            composite_builds_open: false,
            agp_upgrade_open: false,
            agp_current: None,
            agp_plan: Vec::new(),
            agp_upgrade_selected: Vec::new(),
            agp_note: String::new(),
            add_dependency_open: false,
            add_dependency_coordinate: String::new(),
            add_dependency_configuration: "implementation".to_string(),
            add_dependency_edit: None,
            task_output_open: false,
            render_failures_open: false,
            render_failures: Vec::new(),
            compose_preview_open: false,
            compose_targets: Vec::new(),
            compose_selected: None,
            compose_states: Vec::new(),
            compose_states_initial: Vec::new(),
            compose_recompositions: 0,
            compose_samples: Vec::new(),
            compose_cases: Vec::new(),
            compose_group: String::new(),
            compose_theme_background: None,
            compose_render_request: None,
            compose_strings: Vec::new(),
            compose_layout: String::new(),
            // Start clean; errors arrive through note_build_output.
            compile_state: crate::refreshaftererror::after_repair(
                &crate::refreshaftererror::CompileState::default(),
            ),
            compose_animations_open: false,
            compose_animations: Vec::new(),
            live_edit_open: false,
            live_edit_commands: Vec::new(),
            live_edit_error: None,
            git_history_entries: Vec::new(),
            checkpoint_store: crate::checkpoint::Store::new(50),
            checkpoint_preview: Vec::new(),
            performance_mode: crate::perfmode::Mode::default(),
            performance_settings: crate::perfmode::settings(crate::perfmode::Mode::default()),
            suspended_services: Vec::new(),
            extension_host: crate::extsdk::Host::new(),
            extension_selected: 0,
            ui_check_open: false,
            ui_check_issues: Vec::new(),
            ui_check_summary: String::new(),
            recomposition_open: false,
            recompositions: Vec::new(),
            recomposition_rows: Vec::new(),
            recomposition_summary: String::new(),
            preview_run_open: false,
            preview_run_plan: None,
            device_tools_open: false,
            remote_provider: "firebase".to_string(),
            remote_model: "Pixel 7".to_string(),
            remote_ticket: String::new(),
            remote_devices: Vec::new(),
            remote_session: crate::remotedevice::Session::new(),
            snapshot_avd: "Pixel_10a".to_string(),
            snapshot_output: String::new(),
            snapshots: Vec::new(),
            snapshot_name: "quickboot".to_string(),
            snapshot_result: None,
            location_route_text: String::new(),
            location_route_points: Vec::new(),
            location_replay: None,
            posture_name: "Closed".to_string(),
            image_listing: String::new(),
            system_images: Vec::new(),
            battery_level: 100,
            battery_captured: None,
            battery_error: None,
            record_bitrate: "4M".to_string(),
            record_time_limit: 0,
            record_session: None,
            record_phase: crate::sessionrecord::Phase::Idle,
            record_saved_path: None,
            record_error: None,
            rotation_name: "Portrait".to_string(),
            avd_name: "Pixel_10a".to_string(),
            avd_new_name: "Pixel_10a_copy".to_string(),
            deep_link_uri: String::new(),
            deep_link_delivery: None,
            deep_link_check: None,
            split_metadata: String::new(),
            split_abi: "arm64-v8a".to_string(),
            split_density: "xxhdpi".to_string(),
            split_language: "en".to_string(),
            launch_activity_name: ".MainActivity".to_string(),
            launch_plan: None,
            deploy_only_result: None,
            multi_device_outcomes: Vec::new(),
            prelaunch_tasks: crate::prelaunch::default_tasks(),
            prelaunch_chosen: Vec::new(),
            prelaunch_gate: None,
            artifact_open: false,
            artifacts: Vec::new(),
            resource_browser_open: false,
            browser_resources: Vec::new(),
            res_rename_open: false,
            res_rename_kind: "string".to_string(),
            res_rename_old: String::new(),
            res_rename_new: String::new(),
            res_rename_refs: Vec::new(),
            res_rename_plan: Vec::new(),
            manifest_merge_open: false,
            merged_manifest: None,
            manifest_conflicts: Vec::new(),
            manifest_permissions: Vec::new(),
            vector_asset_open: false,
            vector_asset_name: String::new(),
            vector_asset_svg: String::new(),
            translations_open: false,
            translation_table: Vec::new(),
            translation_files: Vec::new(),
            translation_filter: String::new(),
            launcher_icon_open: false,
            launcher_icon_foreground: String::new(),
            launcher_icon_background: String::new(),
            launcher_icon_color: String::new(),
            launcher_icon_round: true,
            res_create_open: false,
            res_create_mode: "file".to_string(),
            res_create_dir: "res/values".to_string(),
            res_create_name: String::new(),
            res_create_extension: "xml".to_string(),
            res_create_kind: "string".to_string(),
            res_create_value: String::new(),
            res_create_qualifiers: String::new(),
            extract_string_open: false,
            extract_string_key: String::new(),
            guidelines_open: false,
            guidelines: Vec::new(),
            guideline_id: String::new(),
            guideline_orientation: String::new(),
            guideline_position: String::new(),
            widget_palette_open: false,
            widget_palette_query: String::new(),
            templates_open: false,
            templates_query: String::new(),
            live_template: None,
            terminal: None,
            terminal_input: String::new(),
            terminal_focus: false,
            terminal_history: crate::terminalhistory::TerminalHistory::new(50),
            recent_locations: crate::recent_locations::RecentLocations::new(50),
            recent_locations_open: false,
            closed_tabs: crate::reopen::ClosedTabs::new(20),
            last_edits: crate::lastedits::LastEdits::new(50),
            numbered_bookmarks: crate::numberedbookmarks::NumberedBookmarks::new(),
            new_file_open: false,
            new_file_query: String::new(),
            new_file_focus: false,
            delete_file_open: false,
            new_module_open: false,
            new_module_name: String::new(),
            new_module_namespace: String::new(),
            new_module_min_sdk: 24,
            new_module_error: None,
            surround_open: false,
            surround_index: 0,
            diff_view: None,
            symbol_index: Vec::new(),
            symbol_index_scanned: false,
            symbol_index_invalidated: false,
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
            coverage_xml: None,
            coverage_versions: Vec::new(),
            file_templates: Vec::new(),
            file_template_name: String::new(),
            file_template_package: String::new(),
            file_template_class: String::new(),
            file_template_values: Vec::new(),
            gradle_run_output: String::new(),
            rotation_error: None,
            layout_mode: LayoutMode::Code,
            editor_light_theme: false,
            theme_dirty: false,
            layout_editor: crate::layout_editor::EditorState::new(),
            layout_attr_text: String::new(),
            layout_attr_padding: String::new(),
            layout_attr_orientation: String::new(),
            layout_attr_id: String::new(),
            layout_attr_margin: String::new(),
            layout_attr_width: String::new(),
            layout_attr_height: String::new(),
            layout_edit_history: Vec::new(),
            layout_edit_history_doc: None,
            preview_device: "Pixel 7".to_string(),
            preview_orientation: crate::previewrotate::Orientation::Portrait,
            preview_theme: String::new(),
            preview_night: false,
            debug: crate::debugger::DebugSession::new(),
            debug_client: None,
            debug_process: None,
            debug_forward: None,
            debug_request_id: 1,
            hex_view: None,
            disk_stamps: HashMap::new(),
            project_stamps: Vec::new(),
            project_poll_at: None,
            markdown_preview_open: false,
            editor_settings: load_editor_settings(),
            keymap: crate::keymap::default_keymap(),
            keymap_edit_action: String::new(),
            keymap_edit_chord: String::new(),
            settings_open: false,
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
            gradle_run_rx: None,
            gradle_run_pid: None,
            git_files: Vec::new(),
            git_error: None,
            git_rx: None,
            git_branches: Vec::new(),
            git_commits: Vec::new(),
            branch_rx: None,
            log_rx: None,
            file_history_open: false,
            file_history_title: String::new(),
            file_history_commits: Vec::new(),
            file_history_rx: None,
            codeowners: Vec::new(),
            apk_path: None,
            apk_entries: Vec::new(),
            apk_analyzer_open: false,
            test_suites: Vec::new(),
            test_results_error: None,
            test_build_started: 0,
            dependency_lines: Vec::new(),
            dependencies_open: false,
            dependencies_rx: None,
            device_manager_open: false,
            device_manager_filter: String::new(),
            device_infos: Vec::new(),
            device_manager_error: None,
            sdk_location: None,
            sdk_error: None,
            sdk_install_package: String::new(),
            sdk_install_version: None,
            sdk_install_plan: None,
            avd_names: Vec::new(),
            emulator_processes: Vec::new(),
            emulator_checked: None,
            boot_wait_rx: None,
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
            mirror_view: (0.0, 0.0),
            mirror_device: (0, 0),
            mirror_drag_from: None,
            mirror_drag_started: None,
            share_server: None,
            share_info: None,
            avd_wizard_open: false,
            avd_wizard_name: "Pixel_API".to_string(),
            avd_wizard_ram: 1024,
            avd_wizard_cores: 2,
            avd_wizard_images: Vec::new(),
            avd_wizard_api: String::new(),
            avd_wizard_abi: String::new(),
            avd_wizard_image: 0,
            avd_wizard_profiles: Vec::new(),
            avd_wizard_profile: 0,
            avd_wizard_error: None,
            avd_wipe_name: String::new(),
            avd_wipe_typed: String::new(),
            avd_wipe_outcome: None,
            avd_home: avd_home(),
        }
    }

    pub fn task(&self) -> Result<String, String> {
        if self.use_custom {
            // Custom tasks may use ${module}, ${variant} and ${project}.
            let config = self.configs.get(self.selected_config);
            let values: Vec<(String, String)> = vec![
                (
                    "module".to_string(),
                    config.map(|c| c.module.clone()).unwrap_or_default(),
                ),
                (
                    "variant".to_string(),
                    config.map(|c| c.variant.clone()).unwrap_or_default(),
                ),
                (
                    "project".to_string(),
                    self.project
                        .as_ref()
                        .map(|path| path.display().to_string())
                        .unwrap_or_default(),
                ),
            ];
            let expanded = crate::stringtemplate::expand(&self.custom_task, &values);
            validate_task(&expanded)?;
            Ok(expanded.trim().to_string())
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
        self.sync_generation += 1;
        let generation = self.sync_generation;
        self.sync = SyncState::Running {
            started: std::time::Instant::now(),
        };
        let (tx, rx) = channel();
        thread::spawn(move || {
            let _ = tx.send((
                generation,
                crate::sync::sync_project_report(&project),
            ));
        });
        self.sync_rx = Some(rx);
    }

    /// Cancel the in-flight sync and discard any late answer.
    ///
    /// Bumping the generation makes a result the worker already sent
    /// unusable even if a receiver is polled again.
    pub fn cancel_sync(&mut self, reason: &str) {
        let active = self.sync_rx.is_some() || self.sync.is_running();
        self.sync_generation += 1;
        self.sync_rx = None;
        if active {
            self.sync = SyncState::Canceled {
                reason: reason.to_string(),
            };
            self.banner = Some(Banner::Info(format!("Sync canceled: {reason}")));
        }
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
            Ok((generation, result)) => {
                if generation != self.sync_generation {
                    // A late answer from a canceled sync: drop it.
                    return;
                }
                match result {
                    Ok(report) => {
                        self.sync_rx = None;
                        self.apply_sync_report_timed(report, elapsed);
                        if let Some(name) = self.demo_variant.take() {
                            if let Some(position) =
                                self.configs.iter().position(|c| c.variant == name)
                            {
                                self.select_config(position);
                            } else {
                                self.banner =
                                    Some(Banner::Error(format!("No synced variant {name}")));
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
                    Err(message) => {
                        self.sync_rx = None;
                        self.sync = SyncState::Failed {
                            message: message.clone(),
                        };
                        self.banner = Some(Banner::Error(format!("Sync failed: {message}")));
                    }
                }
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
        self.apply_sync_report_timed(
            crate::sync::SyncReport {
                model,
                dependencies: Vec::new(),
            },
            std::time::Duration::ZERO,
        );
    }

    /// Apply one sync result, including its declared dependency edges.
    pub fn apply_sync_report(&mut self, report: crate::sync::SyncReport) {
        self.apply_sync_report_timed(report, std::time::Duration::ZERO);
    }

    /// Whether every module of `model` lives inside the open project.
    ///
    /// Relative module dirs are resolved against the project root, so a model
    /// that says `products/android-client` still belongs. With no project open
    /// the model is accepted: headless callers apply sync without a workspace.
    fn model_belongs_to_open_project(&self, model: &crate::sync::ProjectModel) -> bool {
        let Some(project) = &self.project else {
            return true;
        };
        let project = std::path::absolute(project).unwrap_or_else(|_| project.clone());
        model.variants.iter().all(|variant| {
            let dir = if variant.module_dir.is_absolute() {
                variant.module_dir.clone()
            } else {
                project.join(&variant.module_dir)
            };
            let dir = std::path::absolute(&dir).unwrap_or(dir);
            dir.starts_with(&project)
        })
    }

    fn apply_sync_report_timed(
        &mut self,
        report: crate::sync::SyncReport,
        elapsed: std::time::Duration,
    ) {
        let crate::sync::SyncReport {
            model,
            dependencies,
        } = report;
        // A sync result belongs to the project that started it. A worker from
        // the previous project can deliver after a switch; its configurations
        // must not replace the new project's.
        if !self.model_belongs_to_open_project(&model) {
            self.banner = Some(Banner::Info(
                "Ignored a sync result from another project.".to_string(),
            ));
            return;
        }
        self.sync_dependencies = dependencies;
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
        // A sync can replace the variants behind the selected configuration.
        self.refresh_lsp_analysis();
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
            SyncState::Canceled { reason } => Some(format!("Sync canceled: {reason}")),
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

    /// Re-tokenise the active buffer for syntax highlighting.
    ///
    /// Switching tabs tokenises once; later edits reuse every token outside
    /// the changed lines through [`crate::highlight::incremental`]. The token
    /// list is shared with the editor layouter by `Arc`, so a frame costs one
    /// pointer clone instead of copying the whole document's tokens.
    pub fn refresh_highlight(&mut self) {
        let Some(doc) = self.doc() else {
            self.highlight_tokens = std::sync::Arc::new(Vec::new());
            self.highlight_text.clear();
            self.highlight_path = None;
            return;
        };
        let path = doc.path.clone();
        let text = doc.text.clone();
        if self.highlight_path.as_ref() != Some(&path) {
            let line_count = text.split('\n').count();
            self.highlight_tokens = std::sync::Arc::new(crate::highlight::tokens_for_lines(
                &text, 1, line_count,
            ));
        } else if self.highlight_text != text {
            let tokens =
                crate::highlight::incremental(&self.highlight_tokens, &text, &self.highlight_text);
            self.highlight_tokens = std::sync::Arc::new(tokens);
        }
        self.highlight_text = text;
        self.highlight_path = Some(path);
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
        // Manifest components jump to their class.
        if self.goto_manifest_component(path, offset) {
            return Ok(());
        }
        // Version catalog references (libs.foo.bar) jump into the catalog.
        let catalog_jump = {
            let Some(doc) = self.tabs.iter().find(|d| d.path == path) else {
                return Ok(());
            };
            let ext = doc.extension().to_ascii_lowercase();
            if ext == "kts" || ext == "gradle" {
                let text = doc.text.clone();
                self.project
                    .as_ref()
                    .map(|project| project.join("gradle").join("libs.versions.toml"))
                    .and_then(|catalog_path| {
                        let catalog_text = fs::read_to_string(&catalog_path).ok()?;
                        let entries = crate::versioncatalog::parse(&catalog_text);
                        crate::versioncatalog::go_to(&text, offset, &entries)
                            .map(|(_, line)| (catalog_path, line))
                    })
            } else {
                None
            }
        };
        if let Some((catalog_path, line)) = catalog_jump {
            self.open_at_line(&catalog_path, line);
            return Ok(());
        }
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
            // No local resource reference: try the Java/Kotlin interop names
            // (getFoo() <-> foo) before asking the language server.
            if ext == "java" || ext == "kt" {
                if self.goto_interop_declaration(path, offset) {
                    return Ok(());
                }
            }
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

    /// Cross-language interop jump: a Java call `getFoo()` lands on Kotlin
    /// `foo` and a Kotlin property lands on its Java accessor. Returns true
    /// when a declaration was opened or a candidate chooser was filled.
    fn goto_interop_declaration(&mut self, path: &Path, offset: usize) -> bool {
        let Some(doc) = self.tabs.iter().find(|d| d.path == path) else {
            return false;
        };
        let Some(word) = Self::word_at_offset(&doc.text, offset) else {
            return false;
        };
        let files = self.active_variant_files();
        let borrowed: Vec<(String, &str)> = files
            .iter()
            .map(|(path, text)| (path.clone(), text.as_str()))
            .collect();
        let index = crate::project_index::ProjectIndex::build(&borrowed);
        let mut lookup = |name: &str| -> Vec<crate::javakotlin::Decl> {
            index
                .query(name)
                .into_iter()
                .filter(|entry| entry.name == name)
                .map(|entry| crate::javakotlin::Decl {
                    name: entry.name.clone(),
                    path: entry.path.clone(),
                    line: entry.line,
                })
                .collect()
        };
        let origin = path.to_string_lossy();
        match crate::javakotlin::resolve_interop(&word, &origin, &mut lookup) {
            crate::javakotlin::Resolution::Found { resolved, decl } => {
                let target = PathBuf::from(&decl.path);
                self.open_at_line(&target, decl.line);
                if resolved != word {
                    self.banner = Some(Banner::Info(format!("{word} -> {resolved}")));
                }
                true
            }
            crate::javakotlin::Resolution::Ambiguous { resolved, candidates } => {
                let items: Vec<crate::resources::Declaration> = candidates
                    .iter()
                    .map(|decl| interop_declaration(decl, &files))
                    .collect();
                let count = items.len();
                self.declaration_candidates = items;
                self.declaration_candidates_open = true;
                self.banner = Some(Banner::Info(format!(
                    "{word} -> {resolved} has {count} candidate declarations; pick one in the dialog."
                )));
                true
            }
            crate::javakotlin::Resolution::NotFound => false,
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
        if !self.lsp_may_start() {
            self.lsp_error = Some(
                "Language services are paused by the current performance mode.".to_string(),
            );
            return;
        }
        let Some(project) = self.project.clone() else {
            return;
        };
        let analysis = self
            .active_variant()
            .map(crate::kotlin_lsp::AnalysisConfig::from_variant);
        match crate::kotlin_lsp::start(&project, analysis.as_ref()) {
            Ok(client) => {
                self.lsp = Some(client);
                self.lsp_analysis = analysis;
                self.lsp_error = None;
            }
            Err(message) => {
                self.lsp_error = Some(message);
                self.lsp_enabled = false;
            }
        }
    }

    /// The last variant-driven Kotlin analysis refresh, if any.
    pub fn lsp_refresh(&self) -> Option<&LspRefresh> {
        self.lsp_last_refresh.as_ref()
    }

    /// Pick a run configuration. Its variant is the analysis target, so a
    /// running Kotlin server is told about the new source sets and classpath.
    pub fn select_config(&mut self, index: usize) {
        if index >= self.configs.len() {
            return;
        }
        self.selected_config = index;
        self.use_custom = false;
        self.refresh_lsp_analysis();
    }

    /// Hand the active variant's analysis inputs to the Kotlin server.
    ///
    /// With a server running this sends `workspace/didChangeConfiguration`; if
    /// the server cannot take it, the client is dropped so the next Kotlin
    /// file starts a fresh one. With no server the configuration is kept for
    /// the next start. An unchanged variant does nothing.
    fn refresh_lsp_analysis(&mut self) -> Option<LspRefresh> {
        let analysis = self
            .active_variant()
            .map(crate::kotlin_lsp::AnalysisConfig::from_variant)?;
        if self.lsp_analysis.as_ref() == Some(&analysis) {
            return None;
        }
        let sent = match self.lsp.as_ref() {
            Some(client) => Some(client.did_change_configuration(analysis.settings())),
            None => None,
        };
        let outcome = match sent {
            Some(Ok(())) => LspRefresh::Sent(analysis.clone()),
            Some(Err(_)) => {
                self.lsp = None;
                self.lsp_sent.clear();
                LspRefresh::Restart(analysis.clone())
            }
            None => LspRefresh::Queued(analysis.clone()),
        };
        self.lsp_analysis = Some(analysis);
        self.lsp_last_refresh = Some(outcome.clone());
        Some(outcome)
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
    ///
    /// Local inspections are computed first, so they update even when no
    /// language server is configured; a configured server receives the change
    /// as before.
    pub fn lsp_did_change(&mut self, path: &Path) {
        let Some(doc) = self.tabs.iter().find(|doc| doc.path == path) else {
            return;
        };
        let text = doc.text.clone();
        let extension = doc.extension();
        let local = crate::lsp::local_diagnostics(&text, &extension);
        self.local_diagnostics.insert(path.to_path_buf(), local);

        if self.lsp.is_none() {
            return;
        }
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

    /// Server diagnostics for `path` merged with local inspections.
    ///
    /// The server list is never dropped; local findings are added and exact
    /// duplicates collapse. With no server configured this is just the
    /// inspection list, so squiggles and the gutter keep working.
    pub fn lsp_diagnostics(&self, path: &Path) -> Vec<crate::lsp::Diagnostic> {
        let server = self
            .lsp
            .as_ref()
            .map(|client| client.diagnostics_for(path))
            .unwrap_or_default();
        self.merge_diagnostics(path, &server)
    }

    /// Merge `server` diagnostics for `path` with its local inspections.
    pub fn merge_diagnostics(
        &self,
        path: &Path,
        server: &[crate::lsp::Diagnostic],
    ) -> Vec<crate::lsp::Diagnostic> {
        let local = self
            .local_diagnostics
            .get(path)
            .cloned()
            .unwrap_or_else(|| {
                self.tabs
                    .iter()
                    .find(|doc| doc.path == path)
                    .map(|doc| crate::lsp::local_diagnostics(&doc.text, &doc.extension()))
                    .unwrap_or_default()
            });
        crate::lsp::merged_diagnostics(server, &local)
    }

    // -------------------------------------------------------- inspections

    /// Files an inspection run covers: the active buffer or the project.
    ///
    /// Open buffers win over their disk copies in both scopes.
    fn inspection_files(&self, scope: InspectionScope) -> Vec<(String, String)> {
        match scope {
            InspectionScope::ActiveFile => self
                .doc()
                .map(|doc| vec![(doc.path.display().to_string(), doc.text.clone())])
                .unwrap_or_default(),
            InspectionScope::Project => {
                let mut files = self.project_source_files();
                for doc in &self.tabs {
                    let path = doc.path.display().to_string();
                    match files.iter_mut().find(|(known, _)| *known == path) {
                        Some((_, text)) => *text = doc.text.clone(),
                        None => files.push((path, doc.text.clone())),
                    }
                }
                files
            }
        }
    }

    /// Run the current inspection profile over `scope` and store the results.
    ///
    /// Every rule met is added to the profile (enabled at its severity), so a
    /// fresh profile reports findings instead of filtering everything out.
    pub fn run_project_inspections(&mut self, scope: InspectionScope) {
        let files = self.inspection_files(scope);
        let mut hits: Vec<InspectionHit> = Vec::new();
        for (path, text) in &files {
            let extension = Path::new(path)
                .extension()
                .and_then(|extension| extension.to_str())
                .unwrap_or("");
            for finding in crate::inspections::inspect(text, extension) {
                hits.push(InspectionHit {
                    rule: finding.rule.to_string(),
                    path: path.clone(),
                    line: finding.line,
                    message: finding.message,
                    severity: severity_name(finding.severity),
                });
            }
        }

        for hit in &hits {
            if !self
                .inspection_profile
                .rules
                .iter()
                .any(|rule| rule.id == hit.rule)
            {
                self.inspection_profile.rules.push(crate::inspectionrun::Rule {
                    id: hit.rule.clone(),
                    enabled: true,
                    severity: hit.severity.clone(),
                });
            }
        }

        let findings: Vec<(String, String)> = hits
            .iter()
            .map(|hit| (hit.rule.clone(), hit.path.clone()))
            .collect();
        let kept = crate::inspectionrun::run(&self.inspection_profile, &findings);
        self.inspection_hits = hits
            .into_iter()
            .filter(|hit| kept.contains(&(hit.rule.clone(), hit.path.clone())))
            .collect();
        self.inspection_findings = kept;
        self.banner = Some(Banner::Info(self.inspection_summary()));
    }

    /// Problems-view groups: rule name and its sorted paths.
    pub fn inspection_groups(&self) -> Vec<(String, Vec<String>)> {
        crate::inspectionrun::group(&self.inspection_findings)
            .into_iter()
            .map(|(rule, paths)| (rule, paths.into_iter().map(str::to_string).collect()))
            .collect()
    }

    /// One-line Problems header.
    pub fn inspection_summary(&self) -> String {
        crate::inspectionrun::summary(&self.inspection_findings)
    }

    /// Open one stored finding at its path and line.
    pub fn open_inspection(&mut self, index: usize) -> Result<(), String> {
        let Some(hit) = self.inspection_hits.get(index).cloned() else {
            return Err("No finding at that row.".to_string());
        };
        self.open_at_line(Path::new(&hit.path), hit.line);
        Ok(())
    }

    // -------------------------------------------------------- session bridge

    /// Start publishing unsaved documents into `dir`.
    ///
    /// Moving to another directory stops the old bridge first; an active
    /// bridge to the same directory keeps its token.
    pub fn start_session_bridge(&mut self, dir: &Path) {
        if self.session_dir.as_deref() != Some(dir) {
            self.stop_session_bridge();
        }
        self.session_dir = Some(dir.to_path_buf());
        if self.session_token.is_empty() {
            self.session_token = new_session_token();
        }
        self.session_snapshot_revision = 0;
        self.write_session_snapshot();
    }

    /// Exact headless command a user can paste to read this session.
    pub fn session_bridge_command(&self) -> Option<String> {
        let dir = self.session_dir.as_ref()?;
        if self.session_token.is_empty() {
            return None;
        }
        Some(format!(
            "rstudio mcp --session \"{}\" --token {}",
            dir.display(),
            self.session_token
        ))
    }

    /// Stop the bridge and remove its snapshot file.
    pub fn stop_session_bridge(&mut self) {
        if let Some(dir) = self.session_dir.take() {
            let _ = fs::remove_file(dir.join("session.json"));
        }
        self.session_token.clear();
        self.session_snapshot_revision = 0;
    }

    /// The in-memory capability token; empty when the bridge is off.
    pub fn session_token(&self) -> &str {
        &self.session_token
    }

    /// Write the open documents when the session changed since the last write.
    ///
    /// Debounced by a cheap revision (tab count, document versions and text
    /// lengths), so calling it from every poll is harmless.
    fn write_session_snapshot(&mut self) {
        let Some(dir) = self.session_dir.clone() else {
            return;
        };
        let Some(project) = self.project.clone() else {
            return;
        };
        let revision = self.session_revision();
        if revision == self.session_snapshot_revision && dir.join("session.json").exists() {
            return;
        }
        let documents: Vec<(String, String)> = self
            .tabs
            .iter()
            .map(|doc| (doc.path.display().to_string(), doc.text.clone()))
            .collect();
        let info = crate::sessionbridge::SessionInfo {
            pid: std::process::id(),
            token: self.session_token.clone(),
            project_root: project.display().to_string().replace('\\', "/"),
            heartbeat_ms: now_ms(),
        };
        if crate::sessionbridge::write_snapshot(&dir, &info, &documents).is_ok() {
            self.session_snapshot_revision = revision;
        }
    }

    /// Cheap revision of the open documents.
    fn session_revision(&self) -> u64 {
        let mut revision = self.tabs.len() as u64;
        for doc in &self.tabs {
            revision = revision
                .wrapping_mul(31)
                .wrapping_add(doc.version)
                .wrapping_add(doc.text.len() as u64);
        }
        revision
    }

    /// Short status for the status bar.
    pub fn lsp_status(&self) -> Option<String> {
        if let Some(client) = self.lsp.as_ref() {
            let capabilities = client.capability_summary();
            if capabilities.is_empty() {
                Some("Kotlin LSP".to_string())
            } else {
                Some(format!("Kotlin LSP: {capabilities}"))
            }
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
        // Without a Kotlin server, fall back to the local scope-aware search.
        let kotlin_with_server = self.lsp.is_some()
            && self
                .doc()
                .map(|doc| crate::lsp::language_id(&doc.path) == Some("kotlin"))
                .unwrap_or(false);
        if !kotlin_with_server {
            return self.find_usages_locally();
        }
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

    /// Find Usages without a language server: scope-filtered text search.
    ///
    /// The declaration in the active file wins when there is one, so a
    /// same-named class in another package is reported as excluded instead of
    /// merging its usages. Comments and strings are ignored by the scanner.
    fn find_usages_locally(&mut self) -> Result<(), String> {
        let Some(symbol) = self.word_at_caret() else {
            return Err("No symbol at caret.".to_string());
        };
        let origin = self
            .doc()
            .map(|doc| doc.path.display().to_string())
            .unwrap_or_default();
        let files = self.active_variant_files();
        let borrowed: Vec<(String, &str)> = files
            .iter()
            .map(|(path, text)| (path.clone(), text.as_str()))
            .collect();
        let decls = crate::usagescope::parse_declarations(&borrowed);
        let usages = crate::usagescope::parse_usages(&borrowed, &symbol);
        let local: Vec<crate::usagescope::Decl> = decls
            .iter()
            .filter(|decl| decl.path == origin)
            .cloned()
            .collect();
        let chosen = if local.is_empty() { &decls } else { &local };
        let scoped = crate::usagescope::scoped_usages(chosen, &usages, &symbol);
        let summary = crate::usagescope::summary(chosen, &usages, &symbol);
        if scoped.is_empty() {
            self.banner = Some(Banner::Info(format!("No usages of {symbol} found in scope.")));
            return Ok(());
        }
        self.references = scoped
            .iter()
            .map(|usage| crate::lsp::Location {
                path: PathBuf::from(&usage.path),
                line: usage.line.saturating_sub(1),
                character: 0,
            })
            .collect();
        self.references_open = true;
        self.banner = Some(Banner::Info(summary));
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
        // Java has no language server here; the local formatter is
        // selection-aware and preserves the surrounding source.
        if extension == "java" {
            return self.format_java_active();
        }
        // Kotlin without a language server still formats locally: the same
        // brace-aware formatter, with raw-string interiors left untouched.
        if (extension == "kt" || extension == "kts") && self.lsp.is_none() {
            return self.format_kotlin_active();
        }
        let mut range_failed = false;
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
            let (start, end) = (doc.caret.min(doc.anchor), doc.caret.max(doc.anchor));
            if start != end {
                match client.range_formatting(&doc.path, &doc.text, start, end) {
                    Ok(edits) => edits,
                    // Servers without textDocument/rangeFormatting: fall
                    // back to the local selection formatter below.
                    Err(_) => {
                        range_failed = true;
                        Vec::new()
                    }
                }
            } else {
                client.formatting(&doc.path)?
            }
        };
        if range_failed {
            return self.format_kotlin_active();
        }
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

    /// Reformat the active Java buffer, or only the selected lines.
    ///
    /// The selection path goes through [`crate::javafmt::format_selection`],
    /// which keeps everything outside the selected lines byte-identical.
    fn format_java_active(&mut self) -> Result<(), String> {
        let Some(doc) = self.doc_mut() else {
            return Ok(());
        };
        let old = doc.text.clone();
        let (start, end) = (doc.caret.min(doc.anchor), doc.caret.max(doc.anchor));
        let new = if start == end {
            crate::javafmt::format_java(&old)
        } else {
            crate::javafmt::format_selection(&old, start, end)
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

    /// Reformat the active Kotlin buffer, or only the selected lines.
    ///
    /// Used when no Kotlin language server is connected (or when it cannot
    /// format a range). The selection path keeps everything outside the
    /// selected lines byte-identical and never edits raw string contents.
    fn format_kotlin_active(&mut self) -> Result<(), String> {
        let Some(doc) = self.doc_mut() else {
            return Ok(());
        };
        let old = doc.text.clone();
        let (start, end) = (doc.caret.min(doc.anchor), doc.caret.max(doc.anchor));
        let new = if start == end {
            crate::javafmt::format_kotlin(&old)
        } else {
            crate::javafmt::format_kotlin_selection(&old, start, end)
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
        // Rank by the prefix being typed so members that match it come first.
        let prefix = self
            .doc()
            .map(|doc| {
                let chars: Vec<char> = doc.text.chars().take(doc.caret).collect();
                let mut start = chars.len();
                while start > 0
                    && (chars[start - 1].is_alphanumeric() || chars[start - 1] == '_')
                {
                    start -= 1;
                }
                chars[start..].iter().collect::<String>()
            })
            .unwrap_or_default();
        let items = if prefix.is_empty() {
            items
        } else {
            let candidates: Vec<crate::completionrank::Candidate> = items
                .iter()
                .map(|item| crate::completionrank::Candidate {
                    name: item.label.clone(),
                    kind: completion_kind(item),
                    receiver: None,
                })
                .collect();
            let ranked = crate::completionrank::rank(None, &prefix, &candidates);
            let mut used = vec![false; items.len()];
            let mut ordered = Vec::new();
            for candidate in ranked {
                if let Some(position) = candidates.iter().enumerate().position(|(index, c)| {
                    !used[index] && c.name == candidate.name && c.kind == candidate.kind
                }) {
                    used[position] = true;
                    ordered.push(items[position].clone());
                }
            }
            // Nothing matched the prefix: keep the server's list untouched.
            if ordered.is_empty() {
                items
            } else {
                ordered
            }
        };
        self.completions = items;
        self.completion_index = 0;
        self.completion_open = true;
        Ok(())
    }

    /// Completion without a Kotlin server: project members ranked against the
    /// receiver before the caret.
    ///
    /// The receiver type is inferred from declarations in the buffer (see
    /// [`crate::completionrank::resolve_receiver`]) and members are scanned
    /// from the variant's sources. This is a documented heuristic, so items
    /// whose receiver could not be proven say so in their detail instead of
    /// pretending to be typed.
    fn local_complete_at_caret(&mut self) -> Result<(), String> {
        let Some(doc) = self.doc() else {
            return Ok(());
        };
        let language = crate::lsp::language_id(&doc.path);
        if language != Some("kotlin") && language != Some("java") {
            return Ok(());
        }
        let text = doc.text.clone();
        let caret = doc.caret;
        let files = self.active_variant_files();
        let borrowed: Vec<(String, &str)> = files
            .iter()
            .map(|(path, source)| (path.clone(), source.as_str()))
            .collect();
        let members = crate::completionrank::scan_project_members(&borrowed);
        let hierarchy = crate::completionrank::project_hierarchy(&borrowed);
        let receiver = crate::completionrank::resolve_receiver(&text, caret);
        let prefix = typed_prefix(&text, caret);
        let ranked = crate::completionrank::rank_members(&members, &hierarchy, &receiver, &prefix);
        if ranked.is_empty() {
            self.banner = Some(Banner::Info("No completions at the caret.".to_string()));
            return Ok(());
        }
        self.completions = ranked
            .into_iter()
            .map(|ranked| {
                let member = ranked.member;
                let mut detail = format!("{} · {}", member.owner, member.kind);
                if ranked.ambiguous {
                    detail.push_str(" · receiver unresolved");
                }
                crate::lsp::CompletionItem {
                    label: member.name.clone(),
                    detail: Some(detail),
                    insert_text: if member.kind == "method" {
                        format!("{}()", member.name)
                    } else {
                        member.name.clone()
                    },
                    text_edit: None,
                }
            })
            .collect();
        self.completion_index = 0;
        self.completion_open = true;
        Ok(())
    }

    /// Ctrl+Space: Gradle DSL completion in build scripts, LSP elsewhere.
    pub fn complete_at_caret(&mut self) -> Result<(), String> {
        let Some(doc) = self.doc() else {
            return Ok(());
        };
        let path = doc.path.display().to_string();
        if crate::gradledsl::is_build_script(&path) {
            let text = doc.text.clone();
            let offset = doc.caret;
            let suggestions = crate::gradledsl::complete(&text, offset);
            if suggestions.is_empty() {
                self.banner = Some(Banner::Info("No suggestions here.".to_string()));
                return Ok(());
            }
            self.completions = suggestions
                .into_iter()
                .map(|suggestion| crate::lsp::CompletionItem {
                    label: suggestion.label,
                    detail: Some(suggestion.detail),
                    insert_text: suggestion.insert,
                    text_edit: None,
                })
                .collect();
            self.completion_index = 0;
            self.completion_open = true;
            return Ok(());
        }
        if self.lsp.is_some() {
            self.lsp_complete_at_caret()
        } else {
            self.local_complete_at_caret()
        }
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
        let actions = {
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
            let diagnostics = self.lsp_diagnostics(&doc.path);
            client.code_actions(&doc.path, line, character, &diagnostics)?
        };
        if actions.is_empty() {
            self.banner = Some(Banner::Info("No quick fixes at the caret.".to_string()));
            return Ok(());
        }
        self.code_actions = actions;
        self.code_actions_open = true;
        Ok(())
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
    ///
    /// The whole workspace edit is staged first. A target that is neither an
    /// open buffer nor a readable file, or one edit range that does not fit
    /// its document, refuses the batch with every file left untouched.
    fn apply_workspace_edit(&mut self, edit: &crate::lsp::WorkspaceEdit) -> Result<(), String> {
        let staged = {
            let tabs = &self.tabs;
            crate::lsp::stage_workspace_edit(edit, |path| {
                if let Some(doc) = tabs.iter().find(|doc| doc.path.as_path() == path) {
                    Some(doc.text.clone())
                } else if path.is_file() {
                    fs::read_to_string(path).ok()
                } else {
                    None
                }
            })?
        };
        let mut changed = Vec::new();
        for (path, after) in staged {
            if let Some(doc) = self.tabs.iter_mut().find(|doc| doc.path == path) {
                let before = doc.caret_state();
                let old = std::mem::replace(&mut doc.text, after);
                let (caret, anchor) = (doc.caret, doc.anchor);
                doc.set_caret(caret, anchor);
                let after = doc.caret_state();
                doc.record_command(&old, before, after);
                changed.push(path);
            } else {
                write_atomically(&path, after.as_bytes())
                    .map_err(|e| format!("{}: {e}", path.display()))?;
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
        let new_name = self.rename_query.trim().to_string();
        if new_name.is_empty() {
            return Err("Enter a new name.".to_string());
        }
        if self.lsp.is_none() {
            // SEMLOCK (A3.001): without a language server there is no reliable
            // symbol identity, so a lexical rename could rewrite same-named
            // unrelated declarations. Refuse before touching any buffer.
            return Err(
                "Rename needs a language server: without it same-named symbols cannot be told apart."
                    .to_string(),
            );
        }
        let edit = {
            let Some(client) = self.lsp.as_ref() else {
                return Ok(());
            };
            let Some(doc) = self.doc() else {
                return Ok(());
            };
            if crate::lsp::language_id(&doc.path) != Some("kotlin") {
                return Err(
                    "Rename currently supports Kotlin files with a language server.".to_string(),
                );
            }
            let (line, character) = crate::lsp::position_at(&doc.text, doc.caret);
            client.rename(&doc.path, line, character, &new_name)?
        };
        self.rename_open = false;
        if let Some(edit) = edit {
            self.apply_workspace_edit(&edit)?;
        }
        Ok(())
    }

    /// Cross-module rename without a language server: whole-word rename in
    /// every open buffer and project file, skipping comments and strings and
    /// never touching a dirty buffer (it would clobber unsaved work).
    ///
    /// Kept for the explicit-confirmation path of RS-064; unreachable while
    /// SEMLOCK refuses provider-free rename.
    #[allow(dead_code)]
    fn rename_across_project(&mut self, new_name: &str) -> Result<(), String> {
        let Some(symbol) = self.word_at_caret() else {
            return Err("No symbol at caret.".to_string());
        };
        if symbol == new_name {
            self.rename_open = false;
            return Ok(());
        }
        let buffers: Vec<(String, String, bool)> = self
            .tabs
            .iter()
            .map(|doc| (doc.path.display().to_string(), doc.text.clone(), doc.dirty()))
            .collect();
        let results = crate::renamesites::rename_buffers(&buffers, &symbol, new_name);
        // Refuse BEFORE touching any buffer: a lexical rename across files the
        // user never sees would rewrite unrelated same-named symbols and be
        // unrecoverable. No edit happens when this returns Err.
        let unopened: Vec<String> = self
            .project_source_files()
            .into_iter()
            .filter(|(path, _)| {
                !self
                    .tabs
                    .iter()
                    .any(|doc| doc.path.display().to_string() == *path)
            })
            .filter(|(_, text)| crate::renamesites::rename_in_text(text, &symbol, &symbol).1 > 0)
            .map(|(path, _)| path)
            .collect();
        if !unopened.is_empty() {
            return Err(format!(
                "{symbol} is also used in {} unopened file(s); open them or use the language server for a safe project-wide rename.",
                unopened.len()
            ));
        }
        let mut changed_paths = Vec::new();
        for result in &results {
            if result.replaced == 0 {
                continue;
            }
            let Some(doc) = self
                .tabs
                .iter_mut()
                .find(|doc| doc.path.display().to_string() == result.path)
            else {
                continue;
            };
            let old = doc.text.clone();
            let before = doc.caret_state();
            doc.text = result.text.clone();
            let (caret, anchor) = (doc.caret, doc.anchor);
            doc.set_caret(caret, anchor);
            let after = doc.caret_state();
            doc.record_command(&old, before, after);
            changed_paths.push(doc.path.clone());
        }
        for path in changed_paths {
            self.lsp_did_change(&path);
        }
        let (files_changed, replacements) = crate::renamesites::summary(&results);
        self.banner = Some(Banner::Info(format!(
            "Renamed {symbol} -> {new_name}: {replacements} in {files_changed} open buffer(s); undo restores each."
        )));
        self.rename_open = false;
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
        crate::newproject::generate(&spec)?;
        self.new_project = None;
        self.load_project(&spec.destination());

        let activity = spec
            .destination()
            .join("app/src/main/java")
            .join(spec.package_path())
            .join("MainActivity.java");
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
        // A build started for the previous project must not outlive it.
        self.cancel_run();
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
        self.excluded_folders = if self.restore_session {
            saved_excluded_folders(dir)
        } else {
            Vec::new()
        };
        self.tree = scan_tree(dir);
        self.project_stamps = crate::filewatch::snapshot(dir, SKIP_DIRS);
        self.project_poll_at = None;
        // CODEOWNERS drives the owners shown next to changed files.
        self.codeowners = ["CODEOWNERS", ".github/CODEOWNERS", "docs/CODEOWNERS"]
            .iter()
            .find_map(|relative| fs::read_to_string(dir.join(relative)).ok())
            .map(|text| crate::codeowners::parse(&text))
            .unwrap_or_default();
        // Discovery is explicit per project; never carry another project's
        // configurations into this one.
        self.configs.clear();
        self.selected_config = 0;
        self.use_custom = false;
        self.cancel_sync("project switched");
        if !matches!(self.sync, SyncState::Canceled { .. }) {
            self.sync = SyncState::Never;
        }
        self.sync_dependencies.clear();
        // A search still running belongs to the project being left; bump the
        // generation so its late answer can never land in the new project.
        self.find_in_files = crate::findinfiles::FindInFilesState::default();
        self.find_in_files_generation += 1;
        self.find_in_files_rx = None;
        // Test results belong to the project that produced them.
        self.test_suites.clear();
        self.test_results_error = None;
        self.test_build_started = 0;
        // The previous project's language server (and its index) is dropped;
        // a new one starts lazily when the first Kotlin file opens.
        self.lsp = None;
        self.lsp_error = None;
        self.lsp_sent.clear();
        self.lsp_analysis = None;
        self.lsp_last_refresh = None;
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
        self.json_path_open = false;
        self.color_picker_open = false;
        self.terminal = None;
        self.terminal_input.clear();
        self.recent_locations.clear();
        self.recent_locations_open = false;
        self.new_file_open = false;
        self.delete_file_open = false;
        self.new_module_open = false;
        self.surround_open = false;
        self.diff_view = None;
        self.symbol_index.clear();
        self.symbol_index_scanned = false;
        self.symbol_index_invalidated = false;
        self.class_search_open = false;
        self.disk_stamps.clear();
        self.markdown_preview_open = false;
        self.settings_open = false;
        self.clipboard_open = false;
        self.device_files.clear();
        self.device_files_loaded = false;
        self.device_files_error = None;
        self.gradle_tasks.clear();
        self.gradle_tasks_open = false;
        self.gradle_tasks_rx = None;
        self.git_files.clear();
        self.git_error = None;
        self.git_rx = None;
        self.apk_entries.clear();
        self.apk_path = None;
        self.apk_analyzer_open = false;
        self.layout_mode = LayoutMode::Code;
        self.layout_editor = crate::layout_editor::EditorState::new();
        self.layout_attr_text.clear();
        self.layout_attr_padding.clear();
        self.layout_attr_orientation.clear();
        self.layout_attr_id.clear();
        self.layout_attr_margin.clear();
        self.layout_attr_width.clear();
        self.layout_attr_height.clear();
        self.debug = crate::debugger::DebugSession::new();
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
            // Tool-window layout comes last so opening tabs cannot override it.
            if let Some(layout) = saved_layout(dir) {
                self.project_view = layout.project_view;
                self.show_build = layout.show_build;
            }
        }
        // The session snapshot follows the newly opened project. The default
        // directory lives under .idea, which the tree scan already skips.
        let session_dir = self
            .project
            .clone()
            .unwrap_or_else(|| dir.to_path_buf())
            .join(".idea")
            .join("rstudio-session");
        if self.session_dir.as_deref() == Some(session_dir.as_path()) {
            self.write_session_snapshot();
        } else {
            self.start_session_bridge(&session_dir);
        }
    }

    /// Move the caret to the bracket matching the one under it.
    ///
    /// Tries the character under the caret first, then the one just before it,
    /// so the shortcut works right after typing a closing bracket. Does
    /// nothing when there is no balanced partner.
    pub fn jump_to_matching_bracket(&mut self) {
        let Some(doc) = self.doc_mut() else {
            return;
        };
        let target = crate::bracketmatch::matching_bracket(&doc.text, doc.caret).or_else(|| {
            doc.caret.checked_sub(1).and_then(|before| {
                crate::bracketmatch::matching_bracket(&doc.text, before)
            })
        });
        if let Some(target) = target {
            doc.set_caret(target, target);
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
        // Binary files would garble in a text editor (and saving would corrupt
        // them), so they open in the read-only hex view instead. An explicit
        // text BOM (UTF-8/UTF-16) wins over the binary heuristic, because
        // UTF-16 text is full of NUL bytes.
        if let Ok(bytes) = fs::read(path) {
            let has_text_bom = bytes.starts_with(&[0xEF, 0xBB, 0xBF])
                || bytes.starts_with(&[0xFF, 0xFE])
                || bytes.starts_with(&[0xFE, 0xFF]);
            if !has_text_bom && crate::hexdump::looks_binary(&bytes) {
                let mut text = format!(
                    "CRC32 {}   {}\n\n",
                    crate::crc32::crc32_hex(&bytes),
                    crate::byteunit::human(bytes.len() as u64)
                );
                text.push_str(&crate::hexdump::dump_text(&bytes));
                self.hex_view = Some((path.to_path_buf(), text));
                return;
            }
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
        self.remember_layout();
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

    /// Persist the tool-window layout with the project's tabs.
    fn remember_layout(&self) {
        if !self.restore_session {
            return;
        }
        if let Some(project) = self.project.clone() {
            remember_project_layout(
                &project,
                SavedLayout {
                    project_view: self.project_view,
                    show_build: self.show_build,
                },
            );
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

    /// Remember the caret as an edit location, once per line, so
    /// Ctrl+Shift+Backspace returns to where editing actually happened.
    pub fn note_edit_location(&mut self) {
        let Some(doc) = self.doc() else {
            return;
        };
        let path = doc.path.display().to_string();
        let offset = doc.caret;
        let line = line_col_at(&doc.text, offset).0;
        if let Some(last) = self.last_edits.last() {
            if last.path == path && line_col_at(&doc.text, last.offset).0 == line {
                return;
            }
        }
        self.last_edits.record(&path, offset);
    }

    /// Jump back to the previous edit location (Ctrl+Shift+Backspace).
    pub fn go_to_last_edit(&mut self) {
        if let Some(location) = self.last_edits.jump_back() {
            let path = PathBuf::from(&location.path);
            self.open_tab(&path);
            if let Some(doc) = self.tabs.iter_mut().find(|doc| doc.path == path) {
                let offset = location.offset.min(doc.text.chars().count());
                doc.set_caret(offset, offset);
                self.restore_editor = Some((path, offset, offset));
            }
        }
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
        match self.tabs[index].save() {
            Ok(()) => {
                self.invalidate_android_view();
                self.refresh_disk_stamp(&path);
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
        self.save_dirty_for_run()?;

        let module_dir = self.module_dir();
        let mut extra = Vec::new();
        if self.gradle_offline {
            extra.push("--offline".to_string());
        }
        if self.force_rebuild {
            extra.push("--rerun".to_string());
            self.force_rebuild = false;
        }
        let device = self.selected_device.clone();
        self.start_run(
            &project,
            &task,
            module_dir.as_deref(),
            device.as_deref(),
            &extra,
        )
    }

    /// Repeat the last run attempt with its recorded task, module, device and
    /// flags, ignoring the current configuration selection (RS-195).
    pub fn rerun_last(&mut self) -> Result<(), String> {
        if self.is_running() {
            return Err("A run is already in progress".into());
        }
        let Some(last) = self.last_run.clone() else {
            return Err("Nothing to rerun yet; start a run first.".to_string());
        };
        let project = self
            .project
            .clone()
            .ok_or_else(|| "Open a project first".to_string())?;
        if project != last.project {
            return Err("The last run belonged to another project.".to_string());
        }
        self.save_dirty_for_run()?;
        self.start_run(
            &project,
            &last.task,
            last.module_dir.as_deref(),
            last.device.as_deref(),
            &last.extra,
        )
    }

    /// Save every dirty buffer before a run starts; a conflict or I/O error
    /// stops the run instead of building stale sources.
    fn save_dirty_for_run(&mut self) -> Result<(), String> {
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
        Ok(())
    }

    /// Start one run and record exactly what it used, so Rerun can repeat it.
    fn start_run(
        &mut self,
        project: &Path,
        task: &str,
        module_dir: Option<&Path>,
        device: Option<&str>,
        extra: &[String],
    ) -> Result<(), String> {
        // Record the attempt before spawning: Rerun repeats what was tried,
        // even when the child could not start.
        self.last_run = Some(LastRun {
            project: project.to_path_buf(),
            task: task.to_string(),
            module_dir: module_dir.map(Path::to_path_buf),
            device: device.map(str::to_string),
            extra: extra.to_vec(),
        });
        match Run::start(&self.cli, project, task, module_dir, device, extra) {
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

    /// Rebuild the active variant without deploying (RS-095): the assemble
    /// task reruns every action but nothing is installed or launched.
    pub fn rebuild_active(&mut self) -> Result<(), String> {
        let task = self.task()?;
        let extra = self.rebuild_args(&task);
        let borrowed: Vec<&str> = extra.iter().map(String::as_str).collect();
        self.run_gradle_task_args(&task, &borrowed)
    }

    /// Gradle flags for a rebuild of `task`, without the task name itself.
    ///
    /// `gradleflags::rerun_args` owns the rerun policy for any task, not only
    /// assemble. Offline stays out because the runner adds it once.
    pub fn rebuild_args(&self, task: &str) -> Vec<String> {
        let mut args =
            crate::gradleflags::rerun_args(std::slice::from_ref(&task.to_string()), self.gradle_offline);
        args.retain(|arg| arg != task && arg != "--offline");
        args
    }

    /// Output streamed by the last generic Gradle task.
    pub fn gradle_output(&self) -> &str {
        &self.gradle_run_output
    }

    /// Stop the active build (Ctrl+F2).
    pub fn cancel_run(&mut self) {
        if let Some(run) = self.run.as_mut() {
            if run.is_running() {
                run.cancel();
            }
        }
        // A generic Gradle task is a separate child: kill its process tree
        // and verify it stopped instead of just dropping the handle (RS-096).
        if let Some(pid) = self.gradle_run_pid.take() {
            let mut command = Command::new("taskkill");
            command.args(["/PID", &pid.to_string(), "/T", "/F"]);
            crate::processext::hide_window(&mut command);
            match command.output() {
                Ok(output) if output.status.success() => {
                    self.banner = Some(Banner::Info("Gradle task cancelled.".to_string()));
                }
                _ => {
                    self.banner = Some(Banner::Error(format!(
                        "Could not stop Gradle process {pid}."
                    )));
                }
            }
        }
    }

    pub fn poll(&mut self) {
        if let Some(run) = self.run.as_mut() {
            run.poll();
        }
        self.poll_find_in_files();
        // Publish unsaved buffers for the MCP session bridge (cheap when idle).
        self.write_session_snapshot();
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
        // Generic Gradle task result: report it, never deploy.
        let gradle_run = self.gradle_run_rx.as_ref().map(|rx| rx.try_recv());
        match gradle_run {
            Some(Ok((Ok(message), output))) => {
                self.gradle_run_output = output;
                self.banner = Some(Banner::Info(message));
                self.gradle_run_rx = None;
                self.gradle_run_pid = None;
            }
            Some(Ok((Err(message), output))) => {
                self.gradle_run_output = output;
                self.banner = Some(Banner::Error(message));
                self.gradle_run_rx = None;
                self.gradle_run_pid = None;
            }
            Some(Err(TryRecvError::Disconnected)) => {
                self.gradle_run_rx = None;
                self.gradle_run_pid = None;
            }
            _ => {}
        }
        // Per-file history result.
        let history = self.file_history_rx.as_ref().map(|rx| rx.try_recv());
        match history {
            Some(Ok(Ok(commits))) => {
                self.file_history_commits = commits;
                self.file_history_rx = None;
            }
            Some(Ok(Err(message))) => {
                self.banner = Some(Banner::Error(message));
                self.file_history_rx = None;
            }
            Some(Err(TryRecvError::Disconnected)) => self.file_history_rx = None,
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
        let branches = self.branch_rx.as_ref().map(|rx| rx.try_recv());
        match branches {
            Some(Ok(Ok(list))) => {
                self.git_branches = list;
                self.branch_rx = None;
            }
            Some(Ok(Err(message))) => {
                self.git_error = Some(message);
                self.branch_rx = None;
            }
            Some(Err(TryRecvError::Disconnected)) => self.branch_rx = None,
            _ => {}
        }
        let log = self.log_rx.as_ref().map(|rx| rx.try_recv());
        match log {
            Some(Ok(Ok(list))) => {
                self.git_commits = list;
                self.log_rx = None;
            }
            Some(Ok(Err(message))) => {
                self.git_error = Some(message);
                self.log_rx = None;
            }
            Some(Err(TryRecvError::Disconnected)) => self.log_rx = None,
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
        let dependencies = self.dependencies_rx.as_ref().map(|rx| rx.try_recv());
        match dependencies {
            Some(Ok(Ok(lines))) => {
                self.dependency_lines = lines;
                self.dependencies_rx = None;
            }
            Some(Ok(Err(message))) => {
                self.banner = Some(Banner::Error(message));
                self.dependencies_rx = None;
            }
            Some(Err(TryRecvError::Disconnected)) => self.dependencies_rx = None,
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
        // One bounded boot wait, off the UI thread, once a serial is known.
        if self.boot_wait_rx.is_none() {
            let candidate = self
                .emulator_processes
                .iter()
                .find(|(launch, _)| launch.state == crate::emulator::EmulatorState::Booting)
                .and_then(|(launch, _)| Some((launch.avd.clone(), launch.serial.clone()?)));
            if let Some((avd, serial)) = candidate {
                if let Some(adb) = self.sdk_location.as_ref().and_then(|sdk| sdk.adb.clone()) {
                    let (tx, rx) = channel();
                    let wait_serial = serial.clone();
                    thread::spawn(move || {
                        let outcome = crate::emulator::wait_for_boot(
                            &wait_serial,
                            std::time::Duration::from_secs(180),
                            std::time::Duration::from_millis(500),
                            |serial| {
                                let mut command = Command::new(&adb);
                                command.args([
                                    "-s",
                                    serial,
                                    "shell",
                                    "getprop",
                                    "sys.boot_completed",
                                ]);
                                crate::processext::hide_window(&mut command);
                                let output = command.output().map_err(|error| {
                                    format!("could not run adb: {error}")
                                })?;
                                Ok(String::from_utf8_lossy(&output.stdout).to_string())
                            },
                        );
                        let _ = tx.send((avd, outcome));
                    });
                    self.boot_wait_rx = Some(rx);
                }
            }
        }
        if let Some(rx) = self.boot_wait_rx.as_ref() {
            match rx.try_recv() {
                Ok((avd, outcome)) => {
                    self.boot_wait_rx = None;
                    self.apply_boot_outcome(&avd, outcome);
                }
                Err(TryRecvError::Disconnected) => self.boot_wait_rx = None,
                Err(TryRecvError::Empty) => {}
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
        // Project-wide outside changes: a throttled metadata snapshot catches
        // files created, removed or renamed while the project is open.
        let project_poll_due = self
            .project_poll_at
            .map_or(true, |at| at.elapsed() >= std::time::Duration::from_secs(2));
        if project_poll_due {
            if let Some(project) = self.project.clone() {
                self.project_poll_at = Some(std::time::Instant::now());
                let after = crate::filewatch::snapshot(&project, SKIP_DIRS);
                let changes = crate::filewatch::compare_tree(&self.project_stamps, &after);
                if !changes.is_empty() {
                    self.project_stamps = after;
                    self.tree = scan_tree(&project);
                    // The symbol index no longer matches the tree; rescan lazily.
                    self.invalidate_symbol_index();
                    self.banner = Some(Banner::Info(format!(
                        "{} project file(s) changed on disk; tree refreshed.",
                        changes.len()
                    )));
                }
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
                RunPhase::Cancelled => "Run cancelled".to_string(),
                RunPhase::Idle => "Ready".to_string(),
            },
        }
    }

    /// Breadcrumb components for the active file, relative to the project.
    pub fn breadcrumbs(&self) -> Vec<String> {
        self.breadcrumb_crumbs()
            .into_iter()
            .map(|crumb| crumb.label)
            .collect()
    }

    /// Clickable breadcrumb trail for the active file.
    ///
    /// Each crumb targets its own prefix: a directory opens at line 1 and the
    /// file crumb opens the file. Paths outside the project fall back to one
    /// crumb for the file name.
    pub fn breadcrumb_crumbs(&self) -> Vec<crate::breadcrumbs::Crumb> {
        let Some(doc) = self.doc() else {
            return Vec::new();
        };
        let mut crumbs = Vec::new();
        if let Some(project) = self.project.as_ref() {
            if let Ok(relative) = doc.path.strip_prefix(project) {
                let mut target = project.clone();
                for component in relative.components() {
                    target.push(component);
                    crumbs.push(crate::breadcrumbs::Crumb {
                        label: component.as_os_str().to_string_lossy().to_string(),
                        target: Some((target.display().to_string(), 1)),
                    });
                }
                return crumbs;
            }
        }
        crumbs.push(crate::breadcrumbs::Crumb {
            label: doc.file_name(),
            target: Some((doc.path.display().to_string(), 1)),
        });
        crumbs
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
        let listed = crate::adb::locate(None).and_then(|adb| {
            // A dead server is restarted once before the list is trusted.
            crate::adb::ensure_adb_running(&adb)?;
            crate::adb::list_devices(&adb)
        });
        match listed {
            Ok(devices) => {
                self.device_error = None;
                if let Some(selected) = &self.selected_device {
                    if !devices
                        .iter()
                        .any(|d| d.serial == *selected && d.state == "device")
                    {
                        // Keep the explicit selection: a refresh must never
                        // retarget deployment. device_target() refuses the
                        // stale serial, so the user reselects on purpose.
                        self.device_error = Some(format!(
                            "{selected} is disconnected; select a device explicitly"
                        ));
                    }
                } else {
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

    /// Stop the deployed app on the selected device (RS-194).
    ///
    /// This stops the app, not just the local Gradle task: a run started
    /// outside the IDE, or a process that outlived its launcher, is killed by
    /// `am force-stop` on the exact selected serial. No device or package is
    /// refused before adb runs.
    pub fn stop_app(&mut self) -> Result<(), String> {
        let serial = self
            .selected_device
            .clone()
            .ok_or_else(|| "Select a device first.".to_string())?;
        let package = self
            .configs
            .get(self.selected_config)
            .map(|config| config.application_id.clone())
            .filter(|package| !package.trim().is_empty())
            .ok_or_else(|| "Sync the project and pick a run configuration first.".to_string())?;
        let adb = self.adb_path();
        let command = crate::stoprun::command(&serial, &package);
        // Keep the leading `adb`: run_adb_args drops the program name itself.
        let args: Vec<String> = command.split_whitespace().map(str::to_string).collect();
        run_adb_args(&adb, &args)?;
        self.banner = Some(Banner::Info(format!("Stopped {package} on {serial}.")));
        Ok(())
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
        let Some(_serial) = self.selected_device.clone() else {
            self.logcat_error = Some(match &self.device_error {
                Some(error) => error.clone(),
                None => "No devices attached. Connect a device or start an emulator.".to_string(),
            });
            return;
        };
        match crate::adb::locate(None) {
            Ok(adb) => self.start_logcat_with(&adb),
            Err(message) => self.logcat_error = Some(message),
        }
    }

    /// Start logcat through `adb` and refresh the process list it needs.
    pub fn start_logcat_with(&mut self, adb: &Path) {
        if self.logcat.is_some() {
            return;
        }
        let Some(serial) = self.selected_device.clone() else {
            self.logcat_error = Some("No devices attached.".to_string());
            return;
        };
        match crate::adb::LogcatStream::start(adb, &serial) {
            Ok(stream) => {
                self.logcat = Some(stream);
                self.logcat_serial = Some(serial.clone());
                self.logcat_error = None;
                // Package filtering needs the device's process table.
                self.logcat_ps_output = self
                    .run_adb_command(&format!("adb -s {serial} shell ps -A"))
                    .unwrap_or_default();
            }
            Err(message) => self.logcat_error = Some(message),
        }
    }

    pub fn stop_logcat(&mut self) {
        if let Some(mut stream) = self.logcat.take() {
            stream.stop();
        }
    }

    /// Accept one incoming line for `line_generation`, unless paused or stale.
    pub fn accept_logcat_line(&mut self, line: &str, line_generation: u64) -> bool {
        if self.logcat_paused
            || !crate::logcatclear::should_accept(line_generation, self.logcat_generation)
        {
            return false;
        }
        self.logcat_log.push(line.to_string());
        true
    }

    /// Clear the view and start a new generation.
    pub fn clear_logcat(&mut self) {
        self.logcat_generation += 1;
        self.logcat_log = LogBuffer::new();
    }

    /// Keep only log lines whose pid belongs to the app package.
    ///
    /// Returns how many lines were removed. Needs both the package id (run
    /// configuration or active variant) and the stored `ps` output.
    pub fn filter_logcat_to_package(&mut self) -> usize {
        let package = self
            .configs
            .get(self.selected_config)
            .map(|config| config.application_id.clone())
            .filter(|package| !package.trim().is_empty())
            .or_else(|| {
                self.active_variant()
                    .map(|variant| variant.application_id.clone())
                    .filter(|package| !package.is_empty())
            })
            .unwrap_or_default();
        if package.is_empty() || self.logcat_ps_output.is_empty() {
            return 0;
        }
        let lines: Vec<String> = self.logcat_log.iter().cloned().collect();
        let kept =
            crate::logcatpackage::filter_to_package(&lines, &package, &self.logcat_ps_output);
        let removed = lines.len() - kept.len();
        self.logcat_log = LogBuffer::new();
        for line in kept {
            self.logcat_log.push(line);
        }
        removed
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
        let generation = self.logcat_generation;
        for line in lines {
            self.accept_logcat_line(&line, generation);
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
        // Stop a running build first: dropping the handle alone would leave
        // the Gradle process tree alive after its project state is gone.
        self.cancel_run();
        // Save the layout of the project being left before clearing it.
        self.remember_layout();
        self.project = None;
        self.tree.clear();
        self.project_stamps.clear();
        self.project_poll_at = None;
        self.tabs.clear();
        self.active_tab = 0;
        self.run = None;
        self.banner = None;
        self.pending = None;
        self.configs.clear();
        self.selected_config = 0;
        self.use_custom = false;
        self.cancel_sync("project closed");
        if !matches!(self.sync, SyncState::Canceled { .. }) {
            self.sync = SyncState::Never;
        }
        self.stop_session_bridge();
        self.sync_dependencies.clear();
        self.lsp_analysis = None;
        self.lsp_last_refresh = None;
        self.test_suites.clear();
        self.test_results_error = None;
        self.test_build_started = 0;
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
            let whole_words = self.find.whole_words;
            let length = if self.find.regex {
                crate::regexlite::find_all(&self.find.query, &text, !self.find.case_sensitive)
                    .ok()
                    .map(|hits| {
                        let pairs: Vec<(usize, usize)> =
                            hits.iter().map(|hit| (hit.start, hit.end)).collect();
                        if whole_words {
                            crate::wholewords::filter_hits(&text, &pairs)
                        } else {
                            pairs
                        }
                    })
                    .and_then(|pairs| pairs.into_iter().find(|(start, _)| *start == offset))
                    .map(|(start, end)| end - start)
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
            let whole_words = self.find.whole_words;
            if self.find.regex || whole_words {
                // Both regex and whole-word replacement operate on explicit
                // (start, end) hits so multi-char patterns splice correctly.
                let hits: Vec<(usize, usize)> = if self.find.regex {
                    match crate::regexlite::find_all(
                        &self.find.query,
                        &old,
                        !self.find.case_sensitive,
                    ) {
                        Ok(hits) => {
                            let pairs: Vec<(usize, usize)> =
                                hits.iter().map(|hit| (hit.start, hit.end)).collect();
                            if whole_words {
                                crate::wholewords::filter_hits(&old, &pairs)
                            } else {
                                pairs
                            }
                        }
                        Err(message) => {
                            self.banner = Some(Banner::Error(message));
                            return 0;
                        }
                    }
                } else {
                    let length = self.find.query.chars().count();
                    crate::wholewords::find_all(
                        &old,
                        &self.find.query,
                        self.find.case_sensitive,
                    )
                    .into_iter()
                    .map(|start| (start, start + length))
                    .collect()
                };
                if hits.is_empty() {
                    return 0;
                }
                let mut chars: Vec<char> = old.chars().collect();
                for (start, end) in hits.iter().rev() {
                    chars.splice(*start..*end, self.find.replace.chars());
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
        let whole_words = self.find.whole_words;
        let matches = match self.doc() {
            Some(doc) => {
                if regex {
                    // An invalid pattern simply has no matches; the find bar
                    // stays usable while the user is still typing it.
                    crate::regexlite::find_all(&self.find.query, &doc.text, !case_sensitive)
                        .map(|hits| {
                            let pairs: Vec<(usize, usize)> =
                                hits.iter().map(|hit| (hit.start, hit.end)).collect();
                            let pairs = if whole_words {
                                crate::wholewords::filter_hits(&doc.text, &pairs)
                            } else {
                                pairs
                            };
                            pairs.into_iter().map(|(start, _)| start).collect()
                        })
                        .unwrap_or_default()
                } else if whole_words {
                    crate::wholewords::find_all(&doc.text, &self.find.query, case_sensitive)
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
    /// Hide a folder from file search and symbol scans (RS-416).
    ///
    /// The path is stored relative to the project so a moved checkout still
    /// matches, and the list is persisted per project.
    pub fn exclude_folder(&mut self, path: &Path) {
        let Some(project) = self.project.clone() else {
            return;
        };
        let relative = path.strip_prefix(&project).unwrap_or(path);
        self.excluded_folders = crate::excludedfolder::exclude(
            &self.excluded_folders,
            &relative.display().to_string(),
        );
        if self.restore_session {
            remember_excluded_folders(&project, &self.excluded_folders);
        }
    }

    /// Put an excluded folder back into file search.
    pub fn include_folder(&mut self, path: &Path) {
        let Some(project) = self.project.clone() else {
            return;
        };
        let relative = path.strip_prefix(&project).unwrap_or(path);
        self.excluded_folders = crate::excludedfolder::unexclude(
            &self.excluded_folders,
            &relative.display().to_string(),
        );
        if self.restore_session {
            remember_excluded_folders(&project, &self.excluded_folders);
        }
    }

    /// Whether `path` lives under a folder excluded from search.
    ///
    /// Exclusions are stored relative to the project root, so the path is
    /// brought into that space before the segment-boundary check.
    fn is_search_excluded(&self, path: &Path) -> bool {
        let relative = self
            .project
            .as_ref()
            .and_then(|project| path.strip_prefix(project).ok())
            .map(|relative| relative.display().to_string())
            .unwrap_or_else(|| path.display().to_string());
        crate::excludedfolder::is_excluded(&self.excluded_folders, &relative)
    }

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
        self.find_in_files_generation += 1;
        let generation = self.find_in_files_generation;
        self.find_in_files_rx = None;
        self.find_in_files.error = None;
        let query = self.find_in_files.query.clone();
        // Android Studio-style filters in the search field: `file:*.kt case:Aa`.
        let parsed = crate::searchquery::parse(&query);
        if let Some(case_sensitive) = parsed.case_sensitive {
            self.find_in_files.case_sensitive = case_sensitive;
        }
        if let Some(mask) = parsed.file_mask.clone() {
            self.find_in_files.masks = mask;
        }
        let search_text = if parsed.text.is_empty() {
            query.clone()
        } else {
            parsed.text
        };
        let case_sensitive = self.find_in_files.case_sensitive;
        if search_text.is_empty() {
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
                &search_text,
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
        files.retain(|file| {
            crate::filemask::accepts(&masks, &file.path.to_string_lossy())
                && !self.is_search_excluded(&file.path)
        });
        self.find_in_files.results = files;
        self.find_in_files.truncated = outcome.truncated;
        self.find_in_files.selected = 0;
        self.find_in_files.searching = false;
    }

    pub fn step_find_in_files(&mut self, delta: isize) {
        self.find_in_files.step(delta);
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
            let index = crate::lineindex::LineIndex::new(&doc.text);
            let start = index.offset(line, column).unwrap_or(0);
            let end = (start + length).min(doc.text.chars().count());
            doc.set_caret(end, start);
            (start, end, index.line_of(start))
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

    // ------------------------------------------------------- replace in files

    /// Text a file replace works on: the open buffer when there is one, the
    /// disk contents otherwise. Unsaved edits always win over stale disk text.
    fn file_text_for_replace(&self, path: &Path) -> Option<String> {
        if let Some(doc) = self.tabs.iter().find(|doc| doc.path == path) {
            return Some(doc.text.clone());
        }
        fs::read_to_string(path).ok()
    }

    /// Build the project-wide replace preview from the current search results.
    ///
    /// One checkbox row is created per changed line (or per file when the
    /// replacement spans lines), all checked.
    pub fn preview_replace_in_files(&mut self) {
        let query = self.find_in_files.query.clone();
        let replacement = self.find_in_files.replace_with.clone();
        let case_sensitive = self.find_in_files.case_sensitive;
        self.find_in_files.replace_preview.clear();
        for file in &self.find_in_files.results {
            let Some(text) = self.file_text_for_replace(&file.path) else {
                continue;
            };
            if let Some(preview) = crate::findinfiles::preview_replace(
                &file.path,
                file.relative.clone(),
                &text,
                &query,
                &replacement,
                case_sensitive,
            ) {
                self.find_in_files.replace_preview.push(preview);
            }
        }
        let rows: usize = self
            .find_in_files
            .replace_preview
            .iter()
            .map(|preview| preview.lines.len().max(1))
            .sum();
        self.find_in_files_checked = vec![true; rows];
    }

    /// Apply the checked preview rows.
    ///
    /// Open buffers become undoable editor edits; closed files are written to
    /// disk. Returns `(files changed, occurrences replaced)`.
    pub fn apply_checked_replace_in_files(&mut self) -> Result<(usize, usize), String> {
        if self.find_in_files.replace_preview.is_empty() {
            return Err("Preview the replacement first.".to_string());
        }
        let query = self.find_in_files.query.clone();
        let replacement = self.find_in_files.replace_with.clone();
        let case_sensitive = self.find_in_files.case_sensitive;
        let previews = self.find_in_files.replace_preview.clone();
        let checked = std::mem::take(&mut self.find_in_files_checked);

        let mut cursor = 0usize;
        let mut files_changed = 0usize;
        let mut occurrences = 0usize;
        for preview in &previews {
            let rows = preview.lines.len().max(1);
            let checks = checked
                .get(cursor..(cursor + rows).min(checked.len()))
                .unwrap_or_default()
                .to_vec();
            cursor += rows;
            let Some(text) = self.file_text_for_replace(&preview.path) else {
                continue;
            };
            let mut file_occurrences = 0usize;
            let new_text = if preview.lines.is_empty() {
                if checks.first().copied().unwrap_or(true) {
                    let (new_text, count) = crate::findinfiles::replace_all(
                        &text,
                        &query,
                        &replacement,
                        case_sensitive,
                    );
                    file_occurrences = count;
                    new_text
                } else {
                    text.clone()
                }
            } else {
                let mut lines: Vec<String> =
                    text.split_inclusive('\n').map(str::to_string).collect();
                for (index, replace_line) in preview.lines.iter().enumerate() {
                    if !checks.get(index).copied().unwrap_or(true) {
                        continue;
                    }
                    if let Some(line) = lines.get_mut(replace_line.line - 1) {
                        let (new_line, count) = crate::findinfiles::replace_all(
                            line,
                            &query,
                            &replacement,
                            case_sensitive,
                        );
                        if count > 0 {
                            *line = new_line;
                            file_occurrences += count;
                        }
                    }
                }
                lines.concat()
            };
            if new_text == text {
                continue;
            }
            files_changed += 1;
            occurrences += file_occurrences;
            if self.tabs.iter().any(|doc| doc.path == preview.path) {
                self.replace_active_text(&preview.path, &text, &new_text);
            } else {
                fs::write(&preview.path, &new_text).map_err(|e| {
                    format!("Could not write {}: {e}", preview.path.display())
                })?;
            }
        }
        self.find_in_files.replace_preview.clear();
        Ok((files_changed, occurrences))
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
        let relatives: Vec<(PathBuf, String)> = self
            .tree
            .iter()
            .filter(|node| !node.is_dir)
            .map(|node| {
                let relative = project
                    .and_then(|root| node.path.strip_prefix(root).ok())
                    .map(|p| p.to_string_lossy().replace('\\', "/"))
                    .unwrap_or_else(|| node.name.clone());
                (node.path.clone(), relative)
            })
            .collect();
        let names: Vec<String> = relatives
            .iter()
            .map(|(_, relative)| relative.clone())
            .collect();
        crate::fuzzy::matches(&names, query.trim())
            .into_iter()
            .take(50)
            .map(|(index, _)| relatives[index].clone())
            .collect()
    }

    pub fn open_goto_file_path(&mut self, path: &Path) {
        self.goto_file_open = false;
        self.request_file(path);
    }

    /// Did-you-mean file suggestions when Go to File has no hits.
    pub fn file_suggestions(&self, query: &str) -> Vec<(String, usize)> {
        let names: Vec<String> = self
            .tree
            .iter()
            .filter(|node| !node.is_dir)
            .map(|node| node.name.clone())
            .collect();
        crate::levenshtein::suggested(query, &names, 3)
            .into_iter()
            .take(5)
            .map(|(name, distance)| (name.to_string(), distance))
            .collect()
    }

    /// Open a file by base name (stack traces carry only that), at a line.
    pub fn open_file_by_name(&mut self, name: &str, line: usize) -> Result<(), String> {
        let needle = name.replace('\\', "/");
        let needle = needle.rsplit('/').next().unwrap_or(name);
        let found = self
            .tree
            .iter()
            .filter(|node| !node.is_dir && node.name == needle)
            .map(|node| node.path.clone())
            .min_by_key(|path| path.components().count());
        match found {
            Some(path) => {
                self.open_at_line(&path, line);
                Ok(())
            }
            None => Err(format!("{needle} is not in this project.")),
        }
    }

    /// Rebuild the symbol index used by Search Everywhere.
    ///
    /// The scan reports what it could not read, so a symbol that is missing
    /// because of an unreadable or oversized file is disclosed instead of
    /// looking like a deletion.
    pub fn refresh_search_index(&mut self) {
        if self.project.is_none() {
            return;
        }
        let scan = self.project_scan_files();
        let borrowed: Vec<(String, &str)> = scan
            .readable
            .iter()
            .map(|(path, text)| (path.clone(), text.as_str()))
            .collect();
        self.search_index = Some(crate::project_index::ProjectIndex::build(&borrowed));
        let skipped = scan.unreadable.len() + scan.oversized.len();
        if skipped > 0 {
            self.banner = Some(Banner::Info(format!(
                "Search index: {skipped} file(s) excluded ({} unreadable, {} over the size limit).",
                scan.unreadable.len(),
                scan.oversized.len()
            )));
        }
    }

    /// Symbols as (name, path:line) for Search Everywhere.
    pub fn search_symbols(&self) -> Vec<(String, String)> {
        self.search_index
            .as_ref()
            .map(|index| {
                index
                    .query("")
                    .into_iter()
                    .map(|entry| {
                        (
                            entry.name.clone(),
                            format!("{}:{}", entry.path, entry.line),
                        )
                    })
                    .collect()
            })
            .unwrap_or_default()
    }

    /// Project files as (absolute path, text), skipping oversized files.
    /// Composite builds contribute their Kotlin/Java sources too, so
    /// navigation and rename cross the build boundary.
    fn project_source_files(&self) -> Vec<(String, String)> {
        self.project_scan_files().readable
    }

    /// Like `project_source_files`, but keeps track of files that could not
    /// be read or were skipped for size, so a usage scan can report them
    /// instead of silently treating an incomplete scan as complete.
    fn project_scan_files(&self) -> ProjectScanFiles {
        let mut files = ProjectScanFiles::default();
        for node in self.tree.iter().filter(|node| !node.is_dir).take(200_000) {
            let path = node.path.display().to_string();
            if self.is_search_excluded(&node.path) {
                continue;
            }
            let Ok(metadata) = fs::metadata(&node.path) else {
                files.unreadable.push(path);
                continue;
            };
            if metadata.len() > 4 * 1024 * 1024 {
                files.oversized.push((path, metadata.len() as usize));
                continue;
            }
            match fs::read_to_string(&node.path) {
                Ok(text) => files.readable.push((path, text)),
                Err(_) => files.unreadable.push(path),
            }
        }
        for build in self.composite_builds() {
            let root = match &self.project {
                Some(project) => crate::compositebuild::normalize_path(
                    &project.display().to_string(),
                    &build.path,
                ),
                None => build.path.clone(),
            };
            let root = PathBuf::from(root);
            if !root.is_dir() {
                continue;
            }
            walk_android_files(&root, &mut |file| {
                // Included builds are indexed like the main tree: no small
                // fixed cap that would silently hide the last classes.
                if files.readable.len() >= MAX_TREE_ENTRIES {
                    return;
                }
                let extension = file.extension().and_then(|e| e.to_str()).unwrap_or("");
                if extension != "kt" && extension != "java" {
                    return;
                }
                let path = file.display().to_string();
                let Ok(metadata) = fs::metadata(file) else {
                    files.unreadable.push(path);
                    return;
                };
                if metadata.len() > 4 * 1024 * 1024 {
                    files.oversized.push((path, metadata.len() as usize));
                    return;
                }
                match fs::read_to_string(file) {
                    Ok(text) => files.readable.push((path, text)),
                    Err(_) => files.unreadable.push(path),
                }
            });
        }
        files
    }

    /// Included builds declared in settings.gradle(.kts), including nested
    /// composites discovered from each included build's own settings.
    pub fn composite_builds(&self) -> Vec<crate::compositebuild::IncludedBuild> {
        let Some(project) = &self.project else {
            return Vec::new();
        };
        let Some(main_settings) = Self::read_settings(project) else {
            return Vec::new();
        };
        let main_root = project.display().to_string();
        let mut included: Vec<crate::compositebuild::BuildSettings> = Vec::new();
        let mut known: Vec<String> = Vec::new();
        loop {
            let builds = crate::compositebuild::discover(&main_root, &main_settings, &included);
            let mut added = false;
            for build in &builds {
                if known.contains(&build.path) {
                    continue;
                }
                known.push(build.path.clone());
                let root = PathBuf::from(&build.path);
                if let Some(text) = Self::read_settings(&root) {
                    included.push(crate::compositebuild::BuildSettings {
                        root: build.path.clone(),
                        text,
                    });
                    added = true;
                }
            }
            if !added {
                return builds;
            }
        }
    }

    /// Text of `settings.gradle.kts` or `settings.gradle` in `root`.
    fn read_settings(root: &Path) -> Option<String> {
        for name in ["settings.gradle.kts", "settings.gradle"] {
            if let Ok(text) = fs::read_to_string(root.join(name)) {
                return Some(text);
            }
        }
        None
    }

    /// Identifier under, or immediately before, a char offset.
    fn word_at_offset(text: &str, offset: usize) -> Option<String> {
        let chars: Vec<char> = text.chars().collect();
        let is_word = |c: char| c.is_alphanumeric() || c == '_';
        let mut index = offset;
        if index >= chars.len() || !is_word(chars[index]) {
            if index > 0 && is_word(chars[index - 1]) {
                index -= 1;
            } else {
                return None;
            }
        }
        let mut start = index;
        while start > 0 && is_word(chars[start - 1]) {
            start -= 1;
        }
        let mut end = index;
        while end < chars.len() && is_word(chars[end]) {
            end += 1;
        }
        Some(chars[start..end].iter().collect())
    }

    /// Identifier under, or immediately before, the caret.
    fn word_at_caret(&self) -> Option<String> {
        let doc = self.doc()?;
        let offset = offset_of(&doc.text, self.cursor.0, self.cursor.1);
        Self::word_at_offset(&doc.text, offset)
    }

    /// Name of the type enclosing the caret, from the nearest declaration
    /// above it. Good enough to tell an interface method from a free function.
    fn enclosing_type_at_caret(&self) -> Option<String> {
        let doc = self.doc()?;
        let lines: Vec<&str> = doc.text.lines().take(self.cursor.0).collect();
        for line in lines.into_iter().rev() {
            for keyword in ["class ", "interface ", "object ", "enum ", "record "] {
                if let Some(position) = line.find(keyword) {
                    let rest = &line[position + keyword.len()..];
                    let name: String = rest
                        .chars()
                        .take_while(|c| c.is_alphanumeric() || *c == '_')
                        .collect();
                    if !name.is_empty() {
                        return Some(name);
                    }
                }
            }
        }
        None
    }

    /// Go to Implementation (Ctrl+Alt+B): from a type name or an interface
    /// method at the caret to its concrete overrides.
    pub fn goto_implementation_at_caret(&mut self) {
        if self.project.is_none() {
            self.banner = Some(Banner::Info("Open a project first.".to_string()));
            return;
        }
        let Some(word) = self.word_at_caret() else {
            self.banner = Some(Banner::Info("No symbol at caret.".to_string()));
            return;
        };
        let enclosing = self.enclosing_type_at_caret();
        let files = self.active_variant_files();
        let borrowed: Vec<(String, &str)> = files
            .iter()
            .map(|(path, text)| (path.clone(), text.as_str()))
            .collect();
        let mut sites = match &enclosing {
            Some(target) => crate::implementations::find(&borrowed, target, &word),
            None => Vec::new(),
        };
        if !sites.is_empty() {
            // Sites carry the bare method name; add each declaration's
            // parameters so an overload is ranked against the caret's
            // signature instead of every same-named override being offered.
            for site in &mut sites {
                if let Some((_, text)) = borrowed.iter().find(|(path, _)| path == &site.path) {
                    if let Some(line) = text.lines().nth(site.line.saturating_sub(1)) {
                        let params = crate::implementations::signature_params(line);
                        site.method = format!("{}({})", site.method, params.join(","));
                    }
                }
            }
            let params = self
                .doc()
                .and_then(|doc| doc.text.lines().nth(self.cursor.0.saturating_sub(1)))
                .map(crate::implementations::signature_params)
                .unwrap_or_default();
            let target = enclosing.clone().unwrap_or_default();
            let ranked: Vec<crate::implementations::ImplSite> =
                crate::implementations::best_match(&sites, &target, &word, &params)
                    .into_iter()
                    .cloned()
                    .collect();
            if !ranked.is_empty() {
                sites = ranked;
            }
        }
        if sites.is_empty() {
            // The caret may be on the type itself rather than a method.
            sites = crate::implementations::implementations_of(&borrowed, &word)
                .into_iter()
                .map(|(type_name, path, line)| crate::implementations::ImplSite {
                    type_name,
                    method: word.clone(),
                    path,
                    line,
                })
                .collect();
        }
        match sites.len() {
            0 => {
                self.banner = Some(Banner::Error(format!("No implementations of {word} found.")));
            }
            1 => {
                let site = sites.remove(0);
                self.open_at_line(Path::new(&site.path), site.line);
            }
            _ => {
                self.impl_sites = sites;
                self.impl_open = true;
            }
        }
    }

    /// Open one of the Go to Implementation results.
    pub fn open_impl_site(&mut self, index: usize) {
        if let Some(site) = self.impl_sites.get(index) {
            let path = PathBuf::from(&site.path);
            let line = site.line;
            self.open_at_line(&path, line);
        }
        self.impl_open = false;
    }

    /// Go to Implementation results for the chooser.
    pub fn impl_sites(&self) -> &[crate::implementations::ImplSite] {
        &self.impl_sites
    }

    /// Quick Definition (Ctrl+Shift+I): show the declaration of the symbol at
    /// the caret in a popup without leaving the call site.
    pub fn quick_definition_at_caret(&mut self) {
        let Some(doc) = self.doc() else {
            return;
        };
        let path = doc.path.display().to_string();
        let offset = doc.caret;
        let files = self.active_variant_files();
        let borrowed: Vec<(String, &str)> = files
            .iter()
            .map(|(path, text)| (path.clone(), text.as_str()))
            .collect();
        match crate::definition_preview::preview_at(&borrowed, &path, offset) {
            Some(preview) => {
                self.definition_preview = Some(preview);
                self.definition_preview_open = true;
            }
            None => {
                self.banner =
                    Some(Banner::Info("No declaration found for the symbol at the caret.".into()));
            }
        }
    }

    /// Open Change Signature for the method at the caret (Ctrl+F6).
    pub fn open_change_signature(&mut self) {
        self.change_signature_method = self.word_at_caret().unwrap_or_default();
        self.change_signature_index = 0;
        self.change_signature_param.clear();
        self.change_signature_preview.clear();
        self.change_signature_declaration = None;
        self.change_signature_change = None;
        self.change_signature_open = true;
    }

    /// Recompute the call-site preview for the dialog fields. A non-empty
    /// parameter field adds it at the index; an empty one removes that index.
    pub fn preview_change_signature(&mut self) {
        let method = self.change_signature_method.trim().to_string();
        if method.is_empty() {
            self.banner = Some(Banner::Error("Enter the method name.".to_string()));
            return;
        }
        let change = if self.change_signature_param.trim().is_empty() {
            crate::signaturechange::Change::Remove(self.change_signature_index)
        } else {
            let wrapped = format!("({})", self.change_signature_param);
            let Some(param) = crate::signaturechange::parse_params(&wrapped)
                .into_iter()
                .next()
            else {
                self.banner = Some(Banner::Error("Cannot parse that parameter.".to_string()));
                return;
            };
            crate::signaturechange::Change::Add(param, self.change_signature_index)
        };
        self.preview_change_signature_change(change);
    }

    /// Preview an explicit change. The dialog builds add/remove changes from
    /// its fields; tests use this directly for a reorder.
    fn preview_change_signature_change(&mut self, change: crate::signaturechange::Change) {
        let method = self.change_signature_method.trim().to_string();
        if method.is_empty() {
            self.banner = Some(Banner::Error("Enter the method name.".to_string()));
            return;
        }
        // The caret line disambiguates two overloads in the same file.
        let near = self.doc().map(|doc| {
            let offset = doc.caret.min(doc.text.len());
            let line = doc.text[..offset].matches('\n').count() + 1;
            (doc.path.display().to_string(), line)
        });
        let files = self.project_source_files();
        let borrowed: Vec<(String, &str)> = files
            .iter()
            .map(|(path, text)| (path.clone(), text.as_str()))
            .collect();
        let Some(declaration) = crate::signaturechange::find_declaration(
            &borrowed,
            &method,
            near.as_ref().map(|(path, line)| (path.as_str(), *line)),
        ) else {
            self.change_signature_preview.clear();
            self.change_signature_declaration = None;
            self.change_signature_change = None;
            self.banner = Some(Banner::Error(format!(
                "Declaration of `{method}` not found."
            )));
            return;
        };
        let mut preview = crate::signaturechange::preview_calls_safe(
            &borrowed,
            &method,
            &declaration.2,
            &change,
        );
        let skipped =
            crate::signaturechange::skipped_with_reasons(&borrowed, &method, &declaration.2);
        for site in &skipped {
            preview.push(crate::signaturechange::CallPreview {
                path: site.path.clone(),
                line: site.line,
                before: site.before.clone(),
                after: format!("(skipped: {})", site.reason),
                skipped: Some(site.reason.clone()),
            });
        }
        preview.sort_by(|a, b| a.path.cmp(&b.path).then(a.line.cmp(&b.line)));
        let changed = preview.iter().filter(|site| site.skipped.is_none()).count();
        self.change_signature_preview = preview;
        self.change_signature_declaration = Some(declaration);
        self.change_signature_change = Some(change);
        if self.change_signature_preview.is_empty() {
            self.banner = Some(Banner::Info("No call sites found.".to_string()));
        } else if !skipped.is_empty() {
            self.banner = Some(Banner::Info(format!(
                "{changed} call site(s) to change, {} skipped.",
                skipped.len()
            )));
        }
    }

    /// Apply the previewed change to the declaration and every call site.
    pub fn apply_change_signature(&mut self) -> Result<(), String> {
        let Some(change) = self.change_signature_change.clone() else {
            return Err("Preview the change first.".to_string());
        };
        let method = self.change_signature_method.trim().to_string();
        // Group call edits by file: (line, before, after). Skipped sites are
        // preview-only rows and never become edits.
        let mut groups: Vec<(String, Vec<(usize, String, String)>)> = Vec::new();
        for preview in &self.change_signature_preview {
            if preview.skipped.is_some() {
                continue;
            }
            let edit = (preview.line, preview.before.clone(), preview.after.clone());
            match groups.iter_mut().find(|(path, _)| path == &preview.path) {
                Some((_, edits)) => edits.push(edit),
                None => groups.push((preview.path.clone(), vec![edit])),
            }
        }
        // The declaration may live in a file with no call sites, so process
        // that file too.
        if let Some((path, _, _)) = &self.change_signature_declaration {
            if !groups.iter().any(|(group, _)| group == path) {
                groups.push((path.clone(), Vec::new()));
            }
        }
        let mut changed = 0;
        for (path, edits) in groups {
            let path_buf = PathBuf::from(&path);
            let text = match self.tabs.iter().find(|doc| doc.path == path_buf) {
                Some(doc) => doc.text.clone(),
                None => fs::read_to_string(&path_buf).map_err(|e| format!("{path}: {e}"))?,
            };
            let (mut new_text, count) = Self::apply_call_edits(&text, &edits);
            if let Some(rewritten) = Self::rewrite_declaration_params(
                &new_text,
                &method,
                &change,
                self.change_signature_declaration
                    .as_ref()
                    .map(|(_, _, header)| header.as_str()),
            ) {
                new_text = rewritten;
            }
            if new_text == text {
                continue;
            }
            if let Some(doc) = self.tabs.iter_mut().find(|doc| doc.path == path_buf) {
                let old = doc.text.clone();
                let before = doc.caret_state();
                doc.text = new_text;
                let (caret, anchor) = (doc.caret, doc.anchor);
                doc.set_caret(caret, anchor);
                let after = doc.caret_state();
                doc.record_command(&old, before, after);
            } else {
                write_atomically(&path_buf, new_text.as_bytes())
                    .map_err(|e| format!("{path}: {e}"))?;
            }
            changed += count;
        }
        self.change_signature_open = false;
        self.banner = Some(Banner::Info(format!(
            "Changed {method}: {changed} call site(s)."
        )));
        Ok(())
    }

    /// Replace previewed call lines, bottom-up so line numbers stay valid.
    fn apply_call_edits(text: &str, edits: &[(usize, String, String)]) -> (String, usize) {
        let mut lines: Vec<String> = text.lines().map(str::to_string).collect();
        let mut sorted = edits.to_vec();
        sorted.sort_by(|a, b| b.0.cmp(&a.0));
        let mut count = 0;
        for (line, before, after) in sorted {
            let index = line.saturating_sub(1);
            if let Some(current) = lines.get(index) {
                if current.trim() == before.trim() {
                    let indent: String =
                        current.chars().take_while(|c| c.is_whitespace()).collect();
                    lines[index] = format!("{indent}{after}");
                    count += 1;
                }
            }
        }
        let mut out = lines.join("\n");
        if text.ends_with('\n') {
            out.push('\n');
        }
        (out, count)
    }

    /// Rewrite the parameter list of the resolved declaration of `method`.
    ///
    /// With a resolved header only that exact line is touched, so a same-name
    /// overload is never rewritten; without one the old declaration-shape
    /// heuristic is kept as a fallback.
    fn rewrite_declaration_params(
        text: &str,
        method: &str,
        change: &crate::signaturechange::Change,
        header: Option<&str>,
    ) -> Option<String> {
        let declaration = format!("{method}(");
        let mut lines: Vec<String> = text.lines().map(str::to_string).collect();
        for line in lines.iter_mut() {
            if let Some(header) = header {
                if line.trim() != header {
                    continue;
                }
            } else {
                let trimmed = line.trim_start();
                let looks_like_declaration = trimmed.starts_with("fun ")
                    || trimmed.contains(" fun ")
                    || trimmed.contains("void ")
                    || trimmed.contains("public ")
                    || trimmed.contains("private ")
                    || trimmed.contains("protected ");
                if !looks_like_declaration || !trimmed.contains(&declaration) {
                    continue;
                }
            }
            let Some(position) = line.find(&declaration) else {
                continue;
            };
            let start = position + declaration.len();
            let rest = &line[start..];
            let mut depth = 1;
            let mut end = None;
            for (index, c) in rest.char_indices() {
                match c {
                    '(' => depth += 1,
                    ')' => {
                        depth -= 1;
                        if depth == 0 {
                            end = Some(index);
                            break;
                        }
                    }
                    _ => {}
                }
            }
            let Some(end) = end else {
                continue;
            };
            let rewritten = crate::signaturechange::rewrite_signature(&rest[..end], change);
            let new_line = format!("{}{}{}", &line[..start], rewritten, &rest[end..]);
            *line = new_line;
            let mut out = lines.join("\n");
            if text.ends_with('\n') {
                out.push('\n');
            }
            return Some(out);
        }
        None
    }

    /// Project files filtered to the active variant's source sets, so a
    /// symbol resolves from the variant-specific copy first.
    fn active_variant_files(&self) -> Vec<(String, String)> {
        let files = self.project_source_files();
        match self.active_variant() {
            Some(variant) => {
                let name = variant.name.to_lowercase();
                crate::variantsources::active_files(&files, &name)
                    .into_iter()
                    .cloned()
                    .collect()
            }
            None => files,
        }
    }

    /// Open Extract Method for the selection (Ctrl+Alt+M).
    pub fn open_extract_method(&mut self) {
        self.extract_method_name = "extracted".to_string();
        self.extract_method_open = true;
    }

    /// Preview the pending Extract Method selection, if there is one.
    ///
    /// `None` means there is nothing to preview yet (no selection or no
    /// name); `Err` carries the refusal reason for an unsafe selection.
    pub fn extract_method_preview(
        &self,
    ) -> Option<Result<crate::extractmethod::Extraction, String>> {
        let doc = self.doc()?;
        if doc.caret == doc.anchor {
            return None;
        }
        let name = self.extract_method_name.trim();
        if name.is_empty() {
            return None;
        }
        let start = doc.caret.min(doc.anchor);
        let end = doc.caret.max(doc.anchor);
        Some(crate::extractmethod::check(&doc.text, start, end, name))
    }

    /// Extract the selection into a new method (Ctrl+Alt+M).
    pub fn apply_extract_method(&mut self) -> Result<(), String> {
        let (old, path, start, end) = {
            let Some(doc) = self.doc() else {
                return Ok(());
            };
            if doc.caret == doc.anchor {
                return Err("Select the block to extract.".to_string());
            }
            (
                doc.text.clone(),
                doc.path.clone(),
                doc.caret.min(doc.anchor),
                doc.caret.max(doc.anchor),
            )
        };
        let name = self.extract_method_name.trim().to_string();
        if name.is_empty() {
            return Err("Enter a method name.".to_string());
        }
        let new = crate::extractmethod::apply_checked(&old, start, end, &name)
            .map_err(|reason| format!("Cannot extract that selection: {reason}"))?;
        let extraction = crate::extractmethod::check(&old, start, end, &name)
            .map_err(|reason| format!("Cannot extract that selection: {reason}"))?;
        if let Some(doc) = self.tabs.iter_mut().find(|doc| doc.path == path) {
            let before = doc.caret_state();
            doc.text = new;
            let (caret, anchor) = (doc.caret, doc.anchor);
            doc.set_caret(caret, anchor);
            let after = doc.caret_state();
            doc.record_command(&old, before, after);
        }
        self.extract_method_open = false;
        self.lsp_did_change(&path);
        self.banner = Some(Banner::Info(format!(
            "Extracted {}",
            crate::extractmethod::summary(&extraction)
        )));
        Ok(())
    }

    /// Open Inline Variable for the symbol at the caret (Ctrl+Alt+N).
    pub fn open_inline_var(&mut self) {
        self.inline_var_name = self.word_at_caret().unwrap_or_default();
        self.inline_var_open = true;
    }

    /// Inline the variable at the caret (Ctrl+Alt+N).
    pub fn apply_inline_var(&mut self) -> Result<(), String> {
        let (old, path) = {
            let Some(doc) = self.doc() else {
                return Ok(());
            };
            (doc.text.clone(), doc.path.clone())
        };
        let name = self.inline_var_name.trim().to_string();
        if name.is_empty() {
            return Err("Enter the variable name.".to_string());
        }
        // Shadowing and duplicated side effects get their own explanation;
        // the rewrite itself only runs once every safety check has passed.
        crate::inlinevar::safe_to_inline(&old, &name)?;
        let Some(result) = crate::inlinevar::inline(&old, &name) else {
            return Err(format!("Cannot inline {name} safely."));
        };
        self.replace_active_text(&path, &old, &result.text);
        self.inline_var_open = false;
        self.banner = Some(Banner::Info(format!(
            "Inlined {name} at {} use(s).",
            result.replaced
        )));
        Ok(())
    }

    /// Open Introduce Variable for the selection (Ctrl+Alt+V).
    pub fn open_introduce_var(&mut self) {
        let suggestion = self
            .doc()
            .and_then(|doc| {
                let start = doc.caret.min(doc.anchor);
                crate::introducevar::name_at(&doc.text, start)
            })
            .map(|word| word.to_lowercase())
            .unwrap_or_else(|| "value".to_string());
        self.introduce_var_name = suggestion;
        self.introduce_var_open = true;
    }

    /// Introduce a variable for the selection (Ctrl+Alt+V).
    pub fn apply_introduce_var(&mut self) -> Result<(), String> {
        let (old, path, start, end) = {
            let Some(doc) = self.doc() else {
                return Ok(());
            };
            (
                doc.text.clone(),
                doc.path.clone(),
                doc.caret.min(doc.anchor),
                doc.caret.max(doc.anchor),
            )
        };
        let name = self.introduce_var_name.trim().to_string();
        if name.is_empty() {
            return Err("Enter the variable name.".to_string());
        }
        let Some(introduction) = crate::introducevar::introduce(&old, start, end, &name) else {
            return Err(
                "Cannot introduce a variable here: select one line of a side-effect-free expression."
                    .to_string(),
            );
        };
        self.replace_active_text(&path, &old, &introduction.text);
        self.introduce_var_open = false;
        self.banner = Some(Banner::Info(format!(
            "Introduced {} = {}.",
            introduction.name, introduction.expression
        )));
        Ok(())
    }

    /// Replace the active buffer text as one undo step and notify the server.
    fn replace_active_text(&mut self, path: &Path, old: &str, new: &str) {
        if let Some(doc) = self.tabs.iter_mut().find(|doc| doc.path == path) {
            let before = doc.caret_state();
            doc.text = new.to_string();
            let (caret, anchor) = (doc.caret, doc.anchor);
            doc.set_caret(caret, anchor);
            let after = doc.caret_state();
            doc.record_command(old, before, after);
        }
        self.lsp_did_change(path);
    }

    /// Safe Delete (Alt+Delete): delete only when the symbol has no usages
    /// and the local usage scan covered every project file, otherwise show
    /// the remaining usages and the coverage gaps first.
    pub fn safe_delete_at_caret(&mut self) -> Result<(), String> {
        let (text, path) = {
            let Some(doc) = self.doc() else {
                return Ok(());
            };
            (doc.text.clone(), doc.path.clone())
        };
        let Some(symbol) = self.word_at_caret() else {
            return Err("No symbol at caret.".to_string());
        };
        let declaring = path.display().to_string();
        let files = self.project_scan_files();
        let mut sources: Vec<crate::safedelete::SourceFile<'_>> = files
            .readable
            .iter()
            .map(|(path, text)| {
                crate::safedelete::SourceFile::readable(path.clone(), text.as_str())
            })
            .collect();
        for path in &files.unreadable {
            sources.push(crate::safedelete::SourceFile::unreadable(path.clone()));
        }
        for (path, bytes) in &files.oversized {
            sources.push(crate::safedelete::SourceFile::skipped(
                path.clone(),
                crate::safedelete::Incomplete::Oversized {
                    bytes: *bytes,
                    limit: crate::safedelete::MAX_SCAN_BYTES,
                },
            ));
        }
        let scan = crate::safedelete::scan_usages(&sources, &symbol, &declaring);
        if !scan.allows_delete(false) {
            self.safe_delete_symbol = symbol;
            self.safe_delete_usages = scan.usages.clone();
            self.safe_delete_scan = Some(scan);
            self.safe_delete_path = Some(path);
            self.safe_delete_open = true;
            return Ok(());
        }
        let (new_text, removed) = crate::safedelete::delete_declaration(&text, &symbol);
        if removed == 0 {
            return Err(format!("No declaration of {symbol} in this file."));
        }
        self.replace_active_text(&path, &text, &new_text);
        self.banner = Some(Banner::Info(format!(
            "Deleted {symbol} ({removed} line(s))."
        )));
        Ok(())
    }

    /// Confirm a blocked Safe Delete when only coverage was incomplete.
    ///
    /// Remaining usages still block: force never overrides a found reference.
    pub fn safe_delete_force(&mut self) -> Result<(), String> {
        let Some(scan) = self.safe_delete_scan.clone() else {
            return Err("No pending Safe Delete.".to_string());
        };
        if !scan.allows_delete(true) {
            return Err(scan.summary());
        }
        let symbol = self.safe_delete_symbol.clone();
        let Some(path) = self.safe_delete_path.clone() else {
            return Err("No pending Safe Delete.".to_string());
        };
        let Some(text) = self
            .tabs
            .iter()
            .find(|doc| doc.path == path)
            .map(|doc| doc.text.clone())
        else {
            return Err("The declaring file is no longer open.".to_string());
        };
        let (new_text, removed) = crate::safedelete::delete_declaration(&text, &symbol);
        if removed == 0 {
            return Err(format!("No declaration of {symbol} in this file."));
        }
        self.replace_active_text(&path, &text, &new_text);
        self.dismiss_safe_delete();
        self.banner = Some(Banner::Info(format!(
            "Deleted {symbol} ({removed} line(s)) despite incomplete usage coverage."
        )));
        Ok(())
    }

    /// Close the Safe Delete panel and forget its pending result.
    pub fn dismiss_safe_delete(&mut self) {
        self.safe_delete_open = false;
        self.safe_delete_symbol.clear();
        self.safe_delete_usages.clear();
        self.safe_delete_scan = None;
        self.safe_delete_path = None;
    }

    // ------------------------------------------------------- type hierarchy

    /// Open the Type Hierarchy (Ctrl+H) for the type at the caret.
    ///
    /// The word under the caret is tried first, then the enclosing type, so
    /// the popup also works from inside a method. Declarations come from the
    /// project index with open buffers winning over stale disk contents.
    pub fn open_type_hierarchy(&mut self) {
        let Some(doc) = self.doc() else {
            return;
        };
        let text = doc.text.clone();
        let caret = doc.caret;
        let mut candidates = Vec::new();
        if let Some(word) = Self::word_at_offset(&text, caret) {
            candidates.push(word);
        }
        if let Some(enclosing) = enclosing_type_at(&text, caret) {
            if !candidates.contains(&enclosing) {
                candidates.push(enclosing);
            }
        }
        if candidates.is_empty() {
            self.banner = Some(Banner::Error("No type at caret.".to_string()));
            return;
        }

        let mut files = self.project_source_files();
        for tab in &self.tabs {
            let path = tab.path.display().to_string();
            match files.iter_mut().find(|(p, _)| *p == path) {
                Some(entry) => entry.1 = tab.text.clone(),
                None => files.push((path, tab.text.clone())),
            }
        }
        let borrowed: Vec<(String, &str)> = files
            .iter()
            .map(|(path, file_text)| (path.clone(), file_text.as_str()))
            .collect();
        let mut decls = Vec::new();
        for (path, file_text) in &borrowed {
            decls.extend(crate::typehierarchy::parse_declarations(path, file_text));
        }

        for name in candidates {
            let nodes = crate::typehierarchy::tree(&decls, &name);
            if !nodes.is_empty() {
                self.type_hierarchy_name = name;
                self.type_hierarchy_nodes = nodes;
                self.type_hierarchy_decls = decls;
                self.type_hierarchy_open = true;
                return;
            }
        }
        self.banner = Some(Banner::Info(
            "No supertypes or subtypes found for this type.".to_string(),
        ));
    }

    /// Jump from a Type Hierarchy row to its declaration.
    pub fn open_type_hierarchy_node(&mut self, index: usize) {
        let Some(node) = self.type_hierarchy_nodes.get(index).cloned() else {
            return;
        };
        let Some(decl) = crate::typehierarchy::declaration(&self.type_hierarchy_decls, &node.name)
        else {
            return;
        };
        let path = PathBuf::from(&decl.path);
        let line = decl.line;
        self.open_at_line(&path, line);
    }

    /// Open the Call Hierarchy (Ctrl+Alt+C) for the function at the caret.
    ///
    /// The word under the caret names the function. Calls come from the
    /// project index with open buffers winning over stale disk contents.
    pub fn open_call_hierarchy(&mut self) {
        let Some(doc) = self.doc() else {
            return;
        };
        let text = doc.text.clone();
        let caret = doc.caret;
        let Some(name) = Self::word_at_offset(&text, caret) else {
            self.banner = Some(Banner::Error("No function at caret.".to_string()));
            return;
        };

        let mut files = self.project_source_files();
        for tab in &self.tabs {
            let path = tab.path.display().to_string();
            match files.iter_mut().find(|(p, _)| *p == path) {
                Some(entry) => entry.1 = tab.text.clone(),
                None => files.push((path, tab.text.clone())),
            }
        }
        let mut sites = Vec::new();
        for (path, file_text) in &files {
            sites.extend(crate::callhierarchy::parse_calls(path, file_text));
        }

        let nodes = if self.call_hierarchy_show_callers {
            crate::callhierarchy::caller_tree(&sites, &name)
        } else {
            crate::callhierarchy::callee_tree(&sites, &name)
        };
        if nodes.is_empty() {
            self.banner = Some(Banner::Info(
                "No callers or callees found for this function.".to_string(),
            ));
            return;
        }
        self.call_hierarchy_name = name;
        self.call_hierarchy_nodes = nodes;
        self.call_hierarchy_sites = sites;
        self.call_hierarchy_open = true;
    }

    /// Switch the Call Hierarchy between callers and callees and rebuild it.
    pub fn toggle_call_hierarchy_direction(&mut self) {
        self.call_hierarchy_show_callers = !self.call_hierarchy_show_callers;
        let name = self.call_hierarchy_name.clone();
        self.call_hierarchy_nodes = if self.call_hierarchy_show_callers {
            crate::callhierarchy::caller_tree(&self.call_hierarchy_sites, &name)
        } else {
            crate::callhierarchy::callee_tree(&self.call_hierarchy_sites, &name)
        };
    }

    /// Jump from a Call Hierarchy row to the call that reached it.
    pub fn open_call_hierarchy_node(&mut self, index: usize) {
        let Some(node) = self.call_hierarchy_nodes.get(index).cloned() else {
            return;
        };
        let path = PathBuf::from(&node.path);
        self.open_at_line(&path, node.line);
    }

    // --------------------------------------------------- project intelligence

    /// Open Project Intelligence (Ctrl+Alt+P): index the active variant.
    ///
    /// Modules come from the synced model when available; the source scan
    /// still names Gradle modules so the popup is useful before a sync.
    pub fn open_project_intelligence(&mut self) {
        let files = self.active_variant_files();
        let borrowed: Vec<(String, &str)> = files
            .iter()
            .map(|(path, text)| (path.clone(), text.as_str()))
            .collect();
        let mut modules: Vec<String> = Vec::new();
        if let SyncState::Ready { model, .. } = &self.sync {
            for variant in &model.variants {
                modules.push(variant.module_name.clone());
            }
            modules.extend(model.library_modules.iter().cloned());
        }
        self.project_intel_items = crate::projectintel::build(&borrowed, &modules);
        self.project_intel_query.clear();
        self.project_intel_selected = 0;
        self.project_intel_open = true;
    }

    /// Matching rows grouped in display order.
    pub fn project_intel_groups(&self) -> Vec<(crate::projectintel::Group, Vec<usize>)> {
        crate::projectintel::grouped_indices(&self.project_intel_items, &self.project_intel_query)
    }

    /// Flat display order of the matching rows, for keyboard navigation.
    ///
    /// Collapsed groups are skipped so the selection always names a row the
    /// popup is actually drawing.
    pub fn project_intel_flat(&self) -> Vec<usize> {
        self.project_intel_groups()
            .into_iter()
            .filter(|(group, _)| !self.project_intel_collapsed.contains(group))
            .flat_map(|(_, rows)| rows)
            .collect()
    }

    /// Expand or collapse one group.
    pub fn toggle_project_intel_group(&mut self, group: crate::projectintel::Group) {
        if !self.project_intel_collapsed.remove(&group) {
            self.project_intel_collapsed.insert(group);
        }
    }

    /// Activate a row: jump to its source, or report a module with no location.
    pub fn open_project_intel_item(&mut self, index: usize) {
        let Some(item) = self.project_intel_items.get(index).cloned() else {
            return;
        };
        if item.navigable() {
            self.open_at_line(&PathBuf::from(item.path), item.line);
        } else {
            self.banner = Some(Banner::Info(format!(
                "{} · {}",
                item.group.label(),
                item.name
            )));
        }
    }

    // ------------------------------------------------------- change impact

    /// Open Change Impact (Ctrl+Alt+I) for the symbol at the caret.
    ///
    /// The word under the caret wins; inside a method body the enclosing type
    /// is the next best scope. The active file is the origin, so its own
    /// mentions are labelled instead of counted as external dependents.
    pub fn open_change_impact(&mut self) {
        let Some(doc) = self.doc() else {
            return;
        };
        let origin = doc.path.display().to_string();
        let text = doc.text.clone();
        let caret = doc.caret;
        let symbol = Self::word_at_offset(&text, caret)
            .or_else(|| enclosing_type_at(&text, caret));
        let Some(symbol) = symbol else {
            self.banner = Some(Banner::Error("No symbol at caret.".to_string()));
            return;
        };
        let files = self.active_variant_files();
        let borrowed: Vec<(String, &str)> = files
            .iter()
            .map(|(path, source)| (path.clone(), source.as_str()))
            .collect();
        self.impact = Some(crate::impact::analyze(&borrowed, &symbol, Some(&origin)));
        self.impact_selected = 0;
        self.impact_open = true;
    }

    /// Jump to one impacted reference.
    pub fn open_impact_reference(&mut self, index: usize) {
        let Some(reference) = self
            .impact
            .as_ref()
            .and_then(|impact| impact.references.get(index))
        else {
            return;
        };
        let path = PathBuf::from(&reference.path);
        let line = reference.line;
        self.open_at_line(&path, line);
    }

    /// Jump to one probable test file.
    pub fn open_impact_test(&mut self, index: usize) {
        let Some(path) = self.impact.as_ref().and_then(|impact| impact.tests.get(index)) else {
            return;
        };
        let path = PathBuf::from(path);
        self.open_at_line(&path, 1);
    }

    /// Enclosing type, its file text, all parsed type declarations and the
    /// project files, for member generation.
    #[allow(clippy::type_complexity)]
    fn member_generation_context(
        &self,
    ) -> Option<(
        String,
        String,
        Vec<crate::typehierarchy::TypeDecl>,
        Vec<(String, String)>,
    )> {
        let doc = self.doc()?;
        let text = doc.text.clone();
        let type_name = self.enclosing_type_at_caret()?;
        let files = self.project_source_files();
        let borrowed: Vec<(String, &str)> = files
            .iter()
            .map(|(path, file)| (path.clone(), file.as_str()))
            .collect();
        let mut declarations = Vec::new();
        for (path, file_text) in &borrowed {
            declarations.extend(crate::typehierarchy::parse_declarations(path, file_text));
        }
        Some((type_name, text, declarations, files))
    }

    /// Open Generate Overrides (Ctrl+O) for the class at the caret.
    pub fn open_generate_overrides(&mut self) {
        let Some((type_name, class_text, declarations, files)) =
            self.member_generation_context()
        else {
            self.banner = Some(Banner::Error("No enclosing class at caret.".to_string()));
            return;
        };
        let Some(decl) = crate::typehierarchy::declaration(&declarations, &type_name) else {
            self.banner = Some(Banner::Error(format!("{type_name} is not indexed.")));
            return;
        };
        let mut members = Vec::new();
        for supertype in &decl.supertypes {
            let Some(base) = crate::typehierarchy::declaration(&declarations, supertype) else {
                continue;
            };
            let Some((_, base_text)) = files.iter().find(|(path, _)| *path == base.path) else {
                continue;
            };
            members.extend(crate::generateoverrides::inherited_members(
                base_text,
                supertype,
                &class_text,
            ));
        }
        if members.is_empty() {
            self.banner = Some(Banner::Info("No overridable members.".to_string()));
            return;
        }
        self.generate_overrides_selected = vec![true; members.len()];
        self.generate_overrides_members = members;
        self.generate_overrides_open = true;
    }

    /// Insert the chosen overrides after the class's opening brace.
    pub fn apply_generate_overrides(&mut self) -> Result<(), String> {
        let selected: Vec<crate::generateoverrides::InheritedMember> = self
            .generate_overrides_members
            .iter()
            .zip(&self.generate_overrides_selected)
            .filter(|(_, chosen)| **chosen)
            .map(|(member, _)| member.clone())
            .collect();
        if selected.is_empty() {
            return Err("Select at least one member.".to_string());
        }
        let (old, path, type_name) = {
            let Some(doc) = self.doc() else {
                return Ok(());
            };
            let Some(type_name) = self.enclosing_type_at_caret() else {
                return Err("No enclosing class at caret.".to_string());
            };
            (doc.text.clone(), doc.path.clone(), type_name)
        };
        let snippet = {
            let active_path = path.display().to_string();
            match crate::generateoverrides::generate_for_path(&active_path, &selected, "    ") {
                Ok(snippet) => snippet,
                Err(error) => {
                    self.banner = Some(Banner::Error(error));
                    return Ok(());
                }
            }
        };
        let Some(new) = Self::insert_after_class_open(&old, &type_name, &snippet) else {
            return Err("Cannot find the class body.".to_string());
        };
        self.replace_active_text(&path, &old, &new);
        self.generate_overrides_open = false;
        self.banner = Some(Banner::Info(format!(
            "Generated {} override(s).",
            selected.len()
        )));
        Ok(())
    }

    /// Open Implement Methods (Ctrl+I) for the class at the caret.
    ///
    /// Inherited generic members are substituted with the class's type
    /// arguments and compiler-checked before being offered. Problems are
    /// reported in the banner and the dialog stays closed.
    pub fn open_implement_members(&mut self) {
        let Some((type_name, class_text, declarations, files)) =
            self.member_generation_context()
        else {
            self.banner = Some(Banner::Error("No enclosing class at caret.".to_string()));
            return;
        };
        let Some(decl) = crate::typehierarchy::declaration(&declarations, &type_name) else {
            self.banner = Some(Banner::Error(format!("{type_name} is not indexed.")));
            return;
        };
        let mut members = Vec::new();
        let mut problems = Vec::new();
        for supertype in &decl.supertypes {
            let Some(base) = crate::typehierarchy::declaration(&declarations, supertype) else {
                continue;
            };
            let Some((_, base_text)) = files.iter().find(|(path, _)| *path == base.path) else {
                continue;
            };
            match crate::implementmembers::inherited_members_checked(base_text, &class_text) {
                Ok(found) => {
                    for member in found {
                        if !members
                            .iter()
                            .any(|m: &crate::implementmembers::Member| m.name == member.name)
                        {
                            members.push(member);
                        }
                    }
                }
                Err(reported) => problems.extend(reported),
            }
        }
        self.implement_members_problems = problems;
        if !self.implement_members_problems.is_empty() {
            self.implement_members_open = false;
            self.implement_members_members.clear();
            self.implement_members_selected.clear();
            self.banner = Some(Banner::Error(problems_summary(
                &self.implement_members_problems,
            )));
            return;
        }
        if members.is_empty() {
            self.banner = Some(Banner::Info("No abstract members to implement.".to_string()));
            return;
        }
        self.implement_members_selected = vec![true; members.len()];
        self.implement_members_members = members;
        self.implement_members_open = true;
    }

    /// Insert stubs for the chosen abstract members.
    ///
    /// The stubs are compiler-checked; on failure nothing is inserted and the
    /// reported problems are returned.
    pub fn apply_implement_members(&mut self) -> Result<(), String> {
        if !self.implement_members_problems.is_empty() {
            return Err(problems_summary(&self.implement_members_problems));
        }
        let selected: Vec<crate::implementmembers::Member> = self
            .implement_members_members
            .iter()
            .zip(&self.implement_members_selected)
            .filter(|(_, chosen)| **chosen)
            .map(|(member, _)| member.clone())
            .collect();
        if selected.is_empty() {
            return Err("Select at least one member.".to_string());
        }
        let (old, path, type_name) = {
            let Some(doc) = self.doc() else {
                return Ok(());
            };
            let Some(type_name) = self.enclosing_type_at_caret() else {
                return Err("No enclosing class at caret.".to_string());
            };
            (doc.text.clone(), doc.path.clone(), type_name)
        };
        let snippet = crate::implementmembers::stubs_checked(&selected, "    ", "TODO()")
            .map_err(|problems| problems_summary(&problems))?;
        let Some(new) = Self::insert_after_class_open(&old, &type_name, &snippet) else {
            return Err("Cannot find the class body.".to_string());
        };
        self.replace_active_text(&path, &old, &new);
        self.implement_members_open = false;
        self.implement_members_problems.clear();
        self.banner = Some(Banner::Info(format!(
            "Implemented {} member(s).",
            selected.len()
        )));
        Ok(())
    }

    /// Insert `snippet` right after the opening brace of `type_name`'s body.
    fn insert_after_class_open(text: &str, type_name: &str, snippet: &str) -> Option<String> {
        let mut lines: Vec<String> = text.lines().map(str::to_string).collect();
        let needles = [
            format!("class {type_name}"),
            format!("interface {type_name}"),
            format!("object {type_name}"),
            format!("enum {type_name}"),
            format!("record {type_name}"),
        ];
        let mut in_type = false;
        let mut depth = 0i32;
        for (index, line) in lines.iter().enumerate() {
            if !in_type {
                in_type = needles.iter().any(|needle| line.contains(needle.as_str()));
            }
            if !in_type {
                continue;
            }
            depth += line.matches('{').count() as i32;
            depth -= line.matches('}').count() as i32;
            if depth > 0 {
                for (offset, snippet_line) in snippet.lines().enumerate() {
                    lines.insert(index + 1 + offset, snippet_line.to_string());
                }
                let mut out = lines.join("\n");
                if text.ends_with('\n') {
                    out.push('\n');
                }
                return Some(out);
            }
        }
        None
    }

    /// Open Generate Getters and Setters for the active Java file.
    pub fn open_getters_setters(&mut self) {
        let fields = self
            .doc()
            .map(|doc| crate::getterssetters::parse_fields(&doc.text))
            .unwrap_or_default();
        if fields.is_empty() {
            self.banner = Some(Banner::Info("No fields found in this file.".to_string()));
            return;
        }
        self.getters_setters_selected = vec![true; fields.len()];
        self.getters_setters_fields = fields;
        self.getters_setters_open = true;
    }

    /// Insert accessors for the chosen fields.
    pub fn apply_getters_setters(&mut self, getters: bool, setters: bool) -> Result<(), String> {
        let selected: Vec<usize> = self
            .getters_setters_selected
            .iter()
            .enumerate()
            .filter(|(_, chosen)| **chosen)
            .map(|(index, _)| index)
            .collect();
        if selected.is_empty() {
            return Err("Select at least one field.".to_string());
        }
        let mut blocks = Vec::new();
        for index in selected {
            let Some(field) = self.getters_setters_fields.get(index) else {
                continue;
            };
            if getters {
                let method = crate::getterssetters::getter(field);
                if !method.is_empty() {
                    blocks.push(method);
                }
            }
            if setters {
                let method = crate::getterssetters::setter(field);
                if !method.is_empty() {
                    blocks.push(method);
                }
            }
        }
        if blocks.is_empty() {
            return Err("Nothing to generate for these fields.".to_string());
        }
        let indent = "    ";
        let methods = blocks
            .iter()
            .map(|block| {
                block
                    .lines()
                    .map(|line| format!("{indent}{line}"))
                    .collect::<Vec<_>>()
                    .join("\n")
            })
            .collect::<Vec<_>>()
            .join("\n\n");
        let (old, path) = {
            let Some(doc) = self.doc() else {
                return Ok(());
            };
            (doc.text.clone(), doc.path.clone())
        };
        let Some(new) = crate::getterssetters::insert_into_class(&old, &methods) else {
            return Err("No class found in this file.".to_string());
        };
        self.replace_active_text(&path, &old, &new);
        self.getters_setters_open = false;
        self.banner = Some(Banner::Info(format!(
            "Generated {} accessor(s).",
            blocks.len()
        )));
        Ok(())
    }

    /// Resolve the symbol at the caret to an import, prompting when several
    /// types share the short name.
    pub fn auto_import_at_caret(&mut self) {
        let Some(symbol) = self.word_at_caret() else {
            self.banner = Some(Banner::Info("No symbol at caret.".to_string()));
            return;
        };
        let (text, path) = match self.doc() {
            Some(doc) => (doc.text.clone(), doc.path.clone()),
            None => return,
        };
        if !crate::autoimport::needs_import(&text, &symbol) {
            self.banner = Some(Banner::Info(format!(
                "{symbol} is already imported or not used."
            )));
            return;
        }
        let files = self.active_variant_files();
        let borrowed: Vec<(String, &str)> = files
            .iter()
            .map(|(path, text)| (path.clone(), text.as_str()))
            .collect();
        let candidates = crate::autoimport::candidates(&borrowed, &symbol);
        match candidates.len() {
            0 => {
                self.banner = Some(Banner::Error(format!("No type named {symbol} found.")));
            }
            1 => {
                let new_text = crate::autoimport::insert_import(&text, &candidates[0]);
                let imported = candidates[0].fq_name.clone();
                self.replace_active_text(&path, &text, &new_text);
                self.banner = Some(Banner::Info(format!("Imported {imported}.")));
            }
            _ => {
                self.auto_import_symbol = symbol;
                self.auto_import_candidates = candidates;
                self.auto_import_open = true;
            }
        }
    }

    /// Insert the chosen import from the prompt.
    pub fn apply_auto_import(&mut self, index: usize) {
        let Some(candidate) = self.auto_import_candidates.get(index).cloned() else {
            return;
        };
        let (text, path) = match self.doc() {
            Some(doc) => (doc.text.clone(), doc.path.clone()),
            None => return,
        };
        let new_text = crate::autoimport::insert_import(&text, &candidate);
        self.replace_active_text(&path, &text, &new_text);
        self.auto_import_open = false;
        self.banner = Some(Banner::Info(format!("Imported {}.", candidate.fq_name)));
    }

    /// Toggle `--offline` for Gradle invocations.
    pub fn toggle_gradle_offline(&mut self) {
        self.gradle_offline = !self.gradle_offline;
        let state = if self.gradle_offline { "on" } else { "off" };
        self.banner = Some(Banner::Info(format!("Gradle offline mode {state}.")));
    }

    /// Show which JDK will run the Gradle wrapper.
    pub fn open_gradle_jdk(&mut self) {
        let java_home = std::env::var("JAVA_HOME").ok();
        self.open_gradle_jdk_with_env(java_home.as_deref());
    }

    /// Open the JDK selector, resolving `java_home` as the environment fallback.
    pub fn open_gradle_jdk_with_env(&mut self, java_home: Option<&str>) {
        let Some(project) = self.project.clone() else {
            self.banner = Some(Banner::Info("Open a project first.".to_string()));
            return;
        };
        let gradle_properties =
            fs::read_to_string(project.join("gradle.properties")).unwrap_or_default();
        let wrapper = fs::read_to_string(
            project
                .join("gradle")
                .join("wrapper")
                .join("gradle-wrapper.properties"),
        )
        .unwrap_or_default();
        let choice =
            crate::gradlejdk::resolve(&gradle_properties, java_home, &wrapper);
        self.gradle_jdk_options = choice
            .as_ref()
            .map(|choice| crate::gradlejdk::options(choice, java_home, &[]))
            .unwrap_or_default();
        self.gradle_jdk_chosen = choice
            .as_ref()
            .map(|choice| choice.path.clone())
            .unwrap_or_default();
        self.gradle_jdk_choice = choice;
        self.gradle_jdk_wrapper = crate::gradlejdk::wrapper_version(&wrapper);
        self.gradle_jdk_open = true;
    }

    /// Apply the selected JDK and show the resulting status line.
    pub fn apply_gradle_jdk(&mut self) -> Result<(), String> {
        let java_home = std::env::var("JAVA_HOME").ok();
        let chosen = self.gradle_jdk_chosen.clone();
        let status = self.apply_gradle_jdk_choice(&chosen, java_home.as_deref())?;
        self.banner = Some(Banner::Info(status));
        Ok(())
    }

    /// Persist `chosen` (empty clears the pin) and return the status line.
    ///
    /// The pin goes into the project's `gradle.properties`; the status is
    /// resolved again from the written text so it names what Gradle will
    /// actually run. `java_home` is the environment fallback.
    pub fn apply_gradle_jdk_choice(
        &mut self,
        chosen: &str,
        java_home: Option<&str>,
    ) -> Result<String, String> {
        let Some(project) = self.project.clone() else {
            return Err("Open a project first.".to_string());
        };
        let properties_path = project.join("gradle.properties");
        let properties = fs::read_to_string(&properties_path).unwrap_or_default();
        let (updated, verified) = crate::gradlejdk::apply_choice(&properties, chosen);
        if !verified {
            return Err(format!(
                "Could not persist the Gradle JDK in {}.",
                properties_path.display()
            ));
        }
        if updated != properties || !properties_path.exists() {
            self.write_source_text(&properties_path, &updated)?;
        }
        let wrapper = fs::read_to_string(
            project
                .join("gradle")
                .join("wrapper")
                .join("gradle-wrapper.properties"),
        )
        .unwrap_or_default();
        let choice = crate::gradlejdk::resolve(&updated, java_home, &wrapper)
            .ok_or_else(|| "No JDK found.".to_string())?;
        self.gradle_jdk_wrapper = crate::gradlejdk::wrapper_version(&wrapper);
        self.gradle_jdk_options = crate::gradlejdk::options(&choice, java_home, &[]);
        self.gradle_jdk_chosen = choice.path.clone();
        let status = crate::gradlejdk::status(&choice, self.gradle_jdk_wrapper.as_deref());
        self.gradle_jdk_choice = Some(choice);
        Ok(status)
    }

    /// Open the Build Analyzer window.
    pub fn open_build_analyzer(&mut self) {
        self.build_analyzer_tasks.clear();
        self.build_analyzer_open = true;
    }

    /// Load a Gradle profile or build log into the analyzer.
    pub fn load_build_profile(&mut self, path: &Path) -> Result<(), String> {
        let text = fs::read_to_string(path).map_err(|e| format!("{}: {e}", path.display()))?;
        let mut tasks = crate::buildanalyzer::parse_profile(&text);
        if tasks.is_empty() {
            tasks = crate::buildanalyzer::parse_build_output(&text);
        }
        if tasks.is_empty() {
            return Err("No Gradle task timings found in that file.".to_string());
        }
        self.build_analyzer_tasks = tasks;
        Ok(())
    }

    /// Classify the project's source directories as handwritten or generated.
    ///
    /// The dialog lists the roots navigation may open
    /// ([`crate::sourceroots::navigable`]), so a generated class stays reachable
    /// after its task ran; scanning stays on
    /// [`crate::sourceroots::active`] through [`Self::active_source_roots`].
    pub fn open_source_roots(&mut self) {
        let variant = self.source_root_variant();
        self.source_roots = self.navigable_source_roots(&variant);
        self.source_roots_open = true;
    }

    /// Source roots of the project, including generated roots the Gradle model
    /// knows for `variant` even when their directories do not exist yet.
    fn project_source_roots(&self, variant: &str) -> Vec<crate::sourceroots::SourceRoot> {
        let tree_dirs: Vec<String> = self
            .tree
            .iter()
            .filter(|node| node.is_dir)
            .map(|node| node.path.display().to_string())
            .collect();
        crate::sourceroots::project_roots(
            &tree_dirs,
            &self.source_root_module_dir(),
            variant,
            &[],
        )
    }

    /// Roots a scan may read in `variant`: generated roots stay variant-scoped.
    pub fn active_source_roots(&self, variant: &str) -> Vec<crate::sourceroots::SourceRoot> {
        let roots = self.project_source_roots(variant);
        crate::sourceroots::active(&roots, variant)
            .into_iter()
            .cloned()
            .collect()
    }

    /// Roots navigation may open in `variant`, including shared generated ones.
    pub fn navigable_source_roots(&self, variant: &str) -> Vec<crate::sourceroots::SourceRoot> {
        let roots = self.project_source_roots(variant);
        crate::sourceroots::navigable(&roots, variant)
            .into_iter()
            .cloned()
            .collect()
    }

    /// Class index of the roots navigation allows in `variant`.
    pub fn source_class_index(&self, variant: &str) -> Vec<crate::sourceroots::ClassEntry> {
        let roots = self.navigable_source_roots(variant);
        let files = self.source_files_under(&roots);
        crate::sourceroots::class_index(&roots, &files, variant)
    }

    /// Class by fully qualified or simple name in `variant`.
    pub fn find_source_class_in(
        &self,
        name: &str,
        variant: &str,
    ) -> Option<crate::sourceroots::ClassEntry> {
        let index = self.source_class_index(variant);
        crate::sourceroots::find_class(&index, name).cloned()
    }

    /// Class by name for the selected run configuration's variant.
    pub fn find_source_class(&self, name: &str) -> Option<crate::sourceroots::ClassEntry> {
        self.find_source_class_in(name, &self.source_root_variant())
    }

    /// Variant behind the selected run configuration, or an empty name.
    fn source_root_variant(&self) -> String {
        if let Some(variant) = self.active_variant() {
            return variant.name.clone();
        }
        self.configs
            .get(self.selected_config)
            .map(|config| config.variant.clone())
            .unwrap_or_default()
    }

    /// Module directory for generated roots; the project root without one.
    fn source_root_module_dir(&self) -> String {
        self.module_dir()
            .or_else(|| self.project.clone())
            .map(|path| path.display().to_string())
            .unwrap_or_default()
    }

    /// Source and class files under `roots`, plus files already in the tree.
    fn source_files_under(
        &self,
        roots: &[crate::sourceroots::SourceRoot],
    ) -> Vec<String> {
        let mut files: Vec<String> = self
            .tree
            .iter()
            .filter(|node| !node.is_dir)
            .map(|node| node.path.display().to_string())
            .collect();
        for root in roots.iter().filter(|root| root.generated) {
            walk_android_files(&PathBuf::from(&root.path), &mut |file| {
                files.push(file.display().to_string());
            });
        }
        files
    }

    /// Replace whole lines matched by trimmed `before` with `after`.
    fn apply_line_edits(text: &str, edits: &[(usize, String, String)]) -> (String, usize) {
        let mut lines: Vec<String> = text.lines().map(str::to_string).collect();
        let mut count = 0;
        for (line, before, after) in edits {
            let index = line.saturating_sub(1);
            if let Some(current) = lines.get(index) {
                if current.trim() == before.trim() {
                    lines[index] = after.clone();
                    count += 1;
                }
            }
        }
        let mut out = lines.join("\n");
        if text.ends_with('\n') {
            out.push('\n');
        }
        (out, count)
    }

    /// Write whole-file `text` to `path`: buffer when open, disk otherwise.
    fn write_source_text(&mut self, path: &Path, text: &str) -> Result<(), String> {
        if let Some(doc) = self.tabs.iter_mut().find(|doc| doc.path == path) {
            if doc.text == text {
                return Ok(());
            }
            let old = doc.text.clone();
            let before = doc.caret_state();
            doc.text = text.to_string();
            let (caret, anchor) = (doc.caret, doc.anchor);
            doc.set_caret(caret, anchor);
            let after = doc.caret_state();
            doc.record_command(&old, before, after);
        } else {
            write_atomically(path, text.as_bytes())
                .map_err(|e| format!("{}: {e}", path.display()))?;
        }
        Ok(())
    }

    /// Open the AGP Upgrade Assistant with the current version and plan.
    pub fn open_agp_upgrade(&mut self) {
        let files = self.project_source_files();
        let borrowed: Vec<(String, &str)> = files
            .iter()
            .map(|(path, text)| (path.clone(), text.as_str()))
            .collect();
        self.agp_current = crate::agpupgrade::current(&borrowed);
        let latest = crate::agpupgrade::latest_known();
        self.agp_plan = crate::agpupgrade::upgrade_plan(&borrowed, &latest);
        self.agp_upgrade_selected = vec![true; self.agp_plan.len()];
        self.agp_note = match &self.agp_current {
            Some((_, _, version)) => {
                crate::agpupgrade::compatibility_note(version, &latest)
            }
            None => "No Android Gradle Plugin version found in this project.".to_string(),
        };
        self.agp_upgrade_open = true;
    }

    /// Apply the selected AGP upgrade edits and report the resync verdict.
    ///
    /// Only rows checked in [`Self::agp_upgrade_selected`] are considered, and
    /// an edit whose planned `before` line no longer matches the file is
    /// skipped instead of overwriting newer text. Each changed file is written
    /// as one undo step.
    pub fn apply_agp_upgrade(&mut self) -> Result<(), String> {
        if self.agp_plan.is_empty() {
            return Err("Nothing to upgrade.".to_string());
        }
        let selection: Vec<usize> = self
            .agp_upgrade_selected
            .iter()
            .enumerate()
            .filter(|(_, chosen)| **chosen)
            .map(|(index, _)| index)
            .collect();
        let plan = crate::agpupgrade::selected_edits(&self.agp_plan, &selection);
        if plan.is_empty() {
            return Err("Select at least one edit.".to_string());
        }
        let files = self.project_source_files();
        let applied = crate::agpupgrade::apply_edits(&plan, &files);
        if applied.is_empty() {
            return Err("None of the selected edits still match the files.".to_string());
        }
        for (path, text) in &applied {
            self.write_source_text(Path::new(path), text)?;
        }

        // Re-run the planner on the post-upgrade texts for the resync verdict.
        let mut updated = files;
        for (path, text) in &applied {
            if let Some((_, slot)) = updated.iter_mut().find(|(current, _)| current == path) {
                *slot = text.clone();
            }
        }
        let borrowed: Vec<(String, &str)> = updated
            .iter()
            .map(|(path, text)| (path.clone(), text.as_str()))
            .collect();
        let resync = crate::agpupgrade::resync_state(&borrowed, &crate::agpupgrade::latest_known());
        self.agp_upgrade_open = false;
        self.banner = Some(Banner::Info(resync));
        Ok(())
    }

    /// Open the Add Library Dependency dialog.
    pub fn open_add_dependency(&mut self) {
        self.add_dependency_coordinate.clear();
        self.add_dependency_configuration = "implementation".to_string();
        self.add_dependency_edit = None;
        self.add_dependency_open = true;
    }

    /// Compute the build-file edit for the typed coordinate.
    pub fn preview_add_dependency(&mut self) -> Result<(), String> {
        let coordinate = self.add_dependency_coordinate.trim().to_string();
        let Some(dependency) = crate::adddependency::parse_coordinate(&coordinate) else {
            return Err("Use group:artifact:version.".to_string());
        };
        let module = self
            .configs
            .get(self.selected_config)
            .map(|config| config.module.clone())
            .unwrap_or_default();
        if module.is_empty() {
            return Err("Select a module first.".to_string());
        }
        let files = self.project_source_files();
        let borrowed: Vec<(String, &str)> = files
            .iter()
            .map(|(path, text)| (path.clone(), text.as_str()))
            .collect();
        match crate::adddependency::plan(
            &borrowed,
            &module,
            &dependency,
            &self.add_dependency_configuration,
        ) {
            Some(edit) => {
                self.add_dependency_edit = Some(edit);
                Ok(())
            }
            None => Err(format!(
                "{} is already a dependency of {module}, or no build file was found.",
                crate::adddependency::display(&dependency)
            )),
        }
    }

    /// Write the previewed dependency line and verify it against the sync.
    ///
    /// The edit is written first so the dependency listing sees it. Only a
    /// listing that resolves the exact coordinate keeps the edit; otherwise
    /// the original build-file text is written back and the error is shown in
    /// the banner, so no half-applied edit survives.
    pub fn apply_add_dependency(&mut self) -> Result<(), String> {
        let Some(edit) = self.add_dependency_edit.clone() else {
            return Err("Preview the dependency first.".to_string());
        };
        let coordinate = self.add_dependency_coordinate.trim().to_string();
        let Some(dependency) = crate::adddependency::parse_coordinate(&coordinate) else {
            return Err("Use group:artifact:version.".to_string());
        };
        let module = self
            .configs
            .get(self.selected_config)
            .map(|config| config.module.clone())
            .unwrap_or_default();
        if module.is_empty() {
            return Err("Select a module first.".to_string());
        }
        let configuration = self.add_dependency_configuration.clone();
        let files = self.project_source_files();
        let Some((_, original)) = files.iter().find(|(path, _)| path == &edit.path) else {
            return Err(format!("No text for {}.", edit.path));
        };
        let Some(inserted) =
            crate::adddependency::insert(original, &dependency, &configuration)
        else {
            return Err(format!(
                "{} is already a dependency of {module}.",
                crate::adddependency::display(&dependency)
            ));
        };

        // The sync must see the new line, so write it before asking Gradle.
        self.write_source_text(Path::new(&edit.path), &inserted)?;

        let sync_output = match self.dependency_sync_output(&module) {
            Ok(output) => output,
            Err(message) => {
                self.write_source_text(Path::new(&edit.path), original)?;
                self.banner = Some(Banner::Error(message.clone()));
                return Err(message);
            }
        };

        match crate::adddependency::apply_and_verify(
            &files,
            &module,
            &dependency,
            &configuration,
            &sync_output,
        ) {
            Ok(applied) => {
                self.write_source_text(Path::new(&applied.edit.path), &applied.text)?;
                self.add_dependency_open = false;
                self.add_dependency_edit = None;
                self.banner = Some(Banner::Info(format!(
                    "Added {}.",
                    crate::adddependency::display(&dependency)
                )));
                Ok(())
            }
            Err(error) => {
                let message = match &error {
                    crate::adddependency::AddDependencyError::Rejected(message) => {
                        message.clone()
                    }
                    crate::adddependency::AddDependencyError::SyncFailed { message, .. } => {
                        message.clone()
                    }
                };
                // The edit was already written, so restore the original text.
                match error.rollback() {
                    Some(text) => self.write_source_text(Path::new(&edit.path), &text)?,
                    None => self.write_source_text(Path::new(&edit.path), original)?,
                }
                self.banner = Some(Banner::Error(message.clone()));
                Err(message)
            }
        }
    }

    /// Dependency listing for `module`, running the Gradle sync if needed.
    ///
    /// A listing already loaded by the Dependencies window is reused; without
    /// one the module's `dependencies` task runs synchronously (hidden window)
    /// because the edit cannot be verified before the sync finishes.
    fn dependency_sync_output(&mut self, module: &str) -> Result<String, String> {
        let Some(project) = self.project.clone() else {
            return Err("Open a project first.".to_string());
        };
        let wrapper = if cfg!(windows) {
            project.join("gradlew.bat")
        } else {
            project.join("gradlew")
        };
        if !wrapper.is_file() {
            if !self.dependency_lines.is_empty() {
                return Ok(self.dependency_lines.join("\n"));
            }
            return Err("No Gradle wrapper in this project.".to_string());
        }
        let command_line = crate::adddependency::sync_command(module);
        let task = command_line
            .strip_prefix("./gradlew")
            .map(str::trim)
            .unwrap_or("dependencies");
        let mut command = if cfg!(windows) {
            let mut command = Command::new("cmd.exe");
            command.arg("/C").arg(&wrapper);
            command
        } else {
            Command::new(&wrapper)
        };
        command.arg(task);
        if self.gradle_offline {
            command.arg("--offline");
        }
        crate::processext::hide_window(&mut command);
        let output = command
            .current_dir(&project)
            .stdin(Stdio::null())
            .output()
            .map_err(|e| format!("Could not run the dependency sync: {e}"))?;
        let mut text = String::from_utf8_lossy(&output.stdout).to_string();
        text.push_str(&String::from_utf8_lossy(&output.stderr));
        if !output.status.success() {
            return Err(format!(
                "Dependency sync failed: {}",
                text.lines().last().unwrap_or("unknown error")
            ));
        }
        Ok(text)
    }

    /// Locate the APKs for the active variant from AGP output metadata.
    pub fn open_artifact(&mut self) {
        let mut artifacts = Vec::new();
        if let Some(module_dir) = self.module_dir() {
            // AGP writes APK metadata under <module>/build, but a synced
            // module_dir can already be either the module or its build dir.
            // Check both shapes instead of assuming one.
            let mut roots = vec![module_dir.join("outputs").join("apk")];
            roots.push(module_dir.join("build").join("outputs").join("apk"));
            for root in roots {
                if !root.is_dir() {
                    continue;
                }
                walk_android_files(&root, &mut |file| {
                    if file.file_name().and_then(|name| name.to_str())
                        != Some("output-metadata.json")
                    {
                        return;
                    }
                    let Ok(text) = fs::read_to_string(file) else {
                        return;
                    };
                    let outputs_dir = file
                        .parent()
                        .map(|parent| parent.display().to_string())
                        .unwrap_or_default();
                    for mut artifact in crate::builtartifact::parse_metadata(&text) {
                        artifact.path =
                            crate::builtartifact::resolve_path(&outputs_dir, &artifact);
                        artifacts.push(artifact);
                    }
                });
            }
        }
        // The active variant's artifacts come first; the rest stay listed
        // with their variant names instead of being hidden.
        let active = self
            .active_variant()
            .map(|variant| variant.name.to_lowercase())
            .unwrap_or_default();
        artifacts.sort_by(|a, b| {
            let key = |artifact: &crate::builtartifact::Artifact| {
                (!artifact.variant.to_lowercase().contains(&active), artifact.path.clone())
            };
            key(a).cmp(&key(b))
        });
        artifacts.dedup_by(|a, b| a.path == b.path);
        if artifacts.is_empty() {
            self.banner = Some(Banner::Info(
                "No built APK found. Build the variant first.".to_string(),
            ));
            return;
        }
        self.artifacts = artifacts;
        self.artifact_open = true;
    }

    /// Open the resource browser over the project's res directories.
    pub fn open_resource_browser(&mut self) {
        let mut resources = Vec::new();
        for (path, text) in self.project_source_files() {
            let normalized = path.replace('\\', "/");
            if normalized.ends_with(".xml") && normalized.contains("/res/") {
                resources.extend(crate::resourcebrowser::parse(&path, &text));
            }
        }
        if resources.is_empty() {
            self.banner = Some(Banner::Info("No Android resources found.".to_string()));
            return;
        }
        self.browser_resources = resources;
        self.resource_browser_open = true;
    }

    /// Open Rename Resource for the symbol at the caret.
    pub fn open_res_rename(&mut self) {
        self.res_rename_kind = "string".to_string();
        self.res_rename_old = self.word_at_caret().unwrap_or_default();
        self.res_rename_new.clear();
        self.res_rename_refs.clear();
        self.res_rename_plan.clear();
        self.res_rename_open = true;
    }

    /// Find every reference and build the edit plan.
    pub fn preview_res_rename(&mut self) {
        let kind = self.res_rename_kind.trim().to_string();
        let old = self.res_rename_old.trim().to_string();
        let new = self.res_rename_new.trim().to_string();
        if kind.is_empty() || old.is_empty() || new.is_empty() {
            self.res_rename_refs.clear();
            self.res_rename_plan.clear();
            self.banner =
                Some(Banner::Error("Kind, old and new names are required.".into()));
            return;
        }
        let files = self.project_source_files();
        let borrowed: Vec<(String, &str)> = files
            .iter()
            .map(|(path, text)| (path.clone(), text.as_str()))
            .collect();
        self.res_rename_refs = crate::resrename::find_references(&borrowed, &kind, &old);
        self.res_rename_plan = crate::resrename::plan(&borrowed, &kind, &old, &new);
        if self.res_rename_plan.is_empty() {
            self.banner = Some(Banner::Info(format!("No references to @{kind}/{old}.")));
        } else {
            self.banner = Some(Banner::Info(format!(
                "{} reference(s), {} edit(s)",
                self.res_rename_refs.len(),
                self.res_rename_plan.len()
            )));
        }
    }

    /// Apply the planned XML/code edits and file renames.
    ///
    /// Every line edit group is written through [`Self::write_source_text`]:
    /// an open buffer becomes one undo step and a closed file an atomic write.
    pub fn apply_res_rename(&mut self) -> Result<(), String> {
        if self.res_rename_plan.is_empty() {
            return Err("Preview the rename first.".to_string());
        }
        let plan = self.res_rename_plan.clone();
        let mut groups: Vec<(String, Vec<(usize, String, String)>)> = Vec::new();
        let mut renames: Vec<(String, String)> = Vec::new();
        for edit in &plan {
            if edit.line == 0 {
                renames.push((edit.path.clone(), edit.after.clone()));
                continue;
            }
            let entry = (edit.line, edit.before.clone(), edit.after.clone());
            match groups.iter_mut().find(|(path, _)| path == &edit.path) {
                Some((_, edits)) => edits.push(entry),
                None => groups.push((edit.path.clone(), vec![entry])),
            }
        }
        let mut changed = 0;
        for (path, edits) in groups {
            let text = match self.tabs.iter().find(|doc| doc.path == PathBuf::from(&path)) {
                Some(doc) => doc.text.clone(),
                None => fs::read_to_string(&path).map_err(|e| format!("{path}: {e}"))?,
            };
            let (new_text, count) = Self::apply_line_edits(&text, &edits);
            if count > 0 {
                self.write_source_text(Path::new(&path), &new_text)?;
                changed += count;
            }
        }
        for (from, to) in renames {
            fs::rename(&from, &to).map_err(|e| format!("{from}: {e}"))?;
            changed += 1;
        }
        self.res_rename_open = false;
        self.banner = Some(Banner::Info(format!("Renamed resource in {changed} place(s).")));
        Ok(())
    }

    /// Inspect the variant's merged manifest with per-attribute origins.
    ///
    /// AGP's own `manifest-merger-blame` report is the source of truth when
    /// the build wrote one; the local manifest assembly is only a fallback.
    /// Permissions of the merged result are then attributed to the merge
    /// inputs, with the app manifest owning its own declarations.
    pub fn open_merged_manifest(&mut self) {
        let Some(variant) = self.active_variant().cloned() else {
            self.banner = Some(Banner::Error("Sync the project first.".to_string()));
            return;
        };
        let manifests: Vec<(String, String)> = variant
            .manifests
            .iter()
            .filter_map(|path| {
                fs::read_to_string(path)
                    .ok()
                    .map(|text| (path.display().to_string(), text))
            })
            .collect();
        let merged = manifest_blame_report(&variant)
            .and_then(|path| {
                let text = fs::read_to_string(&path).ok()?;
                crate::manifestmerge::parse_blame(&path.display().to_string(), &text)
            })
            .or_else(|| {
                if manifests.is_empty() {
                    return None;
                }
                let borrowed: Vec<(String, &str)> = manifests
                    .iter()
                    .map(|(path, text)| (path.clone(), text.as_str()))
                    .collect();
                Some(crate::manifestmerge::merge(&borrowed))
            });
        let Some(merged) = merged else {
            self.banner = Some(Banner::Info(
                "No manifests found for this variant.".to_string(),
            ));
            return;
        };

        // The app manifest owns its permissions even when a library input is
        // listed first; everything else is library or unknown provenance.
        let app_manifest = variant
            .manifests
            .iter()
            .map(|path| path.display().to_string())
            .find(|path| path.replace('\\', "/").ends_with("src/main/AndroidManifest.xml"))
            .or_else(|| {
                variant
                    .manifests
                    .first()
                    .map(|path| path.display().to_string())
            })
            .unwrap_or_default();
        let merged_xml = crate::manifestmerge::to_xml(&merged);
        let borrowed: Vec<(String, &str)> = manifests
            .iter()
            .map(|(path, text)| (path.clone(), text.as_str()))
            .collect();
        self.manifest_permissions =
            crate::manifestinfo::locate_permissions(&merged_xml, &borrowed, &app_manifest);
        self.manifest_conflicts = crate::manifestmerge::conflicts(&merged);
        self.merged_manifest = Some(merged);
        self.manifest_merge_open = true;
    }

    /// Open the Vector Asset importer.
    pub fn open_vector_asset(&mut self) {
        self.vector_asset_name = "ic_imported".to_string();
        self.vector_asset_svg.clear();
        self.vector_asset_open = true;
    }

    /// Generate the vector drawable from the pasted SVG and save it.
    pub fn save_vector_asset(&mut self, path: &Path) -> Result<(), String> {
        let drawable = crate::vectorasset::import(&self.vector_asset_name, &self.vector_asset_svg)?;
        fs::write(path, drawable).map_err(|e| format!("{}: {e}", path.display()))?;
        self.vector_asset_open = false;
        self.banner = Some(Banner::Info(format!("Wrote {}", path.display())));
        Ok(())
    }

    /// Load every values-*/strings.xml into the translations table.
    pub fn open_translations(&mut self) {
        let mut files: Vec<(String, String)> = Vec::new();
        for (path, text) in self.project_source_files() {
            let normalized = path.replace('\\', "/");
            if normalized.ends_with(".xml")
                && normalized.contains("/res/values")
                && normalized.contains("strings")
            {
                files.push((path, text));
            }
        }
        if files.is_empty() {
            self.banner = Some(Banner::Info("No strings.xml files found.".to_string()));
            return;
        }
        let borrowed: Vec<(String, &str)> = files
            .iter()
            .map(|(path, text)| (path.clone(), text.as_str()))
            .collect();
        self.translation_table = crate::translations::table(&borrowed);
        self.translation_files = files;
        self.translations_open = true;
    }

    /// Save edited translation values back to their values files.
    pub fn save_translations(&mut self) -> Result<(), String> {
        let borrowed: Vec<(String, &str)> = self
            .translation_files
            .iter()
            .map(|(path, text)| (path.clone(), text.as_str()))
            .collect();
        let plan = crate::translations::save_plan(&self.translation_table, &borrowed);
        if plan.is_empty() {
            self.banner = Some(Banner::Info("No translation changes to save.".to_string()));
            return Ok(());
        }
        let mut changed = 0;
        for (path, line, value) in plan {
            let path_buf = PathBuf::from(&path);
            let text = match self.tabs.iter().find(|doc| doc.path == path_buf) {
                Some(doc) => doc.text.clone(),
                None => fs::read_to_string(&path_buf).map_err(|e| format!("{path}: {e}"))?,
            };
            let mut lines: Vec<String> = text.lines().map(str::to_string).collect();
            let index = line.saturating_sub(1);
            if let Some(current) = lines.get(index) {
                if let (Some(open), Some(close)) = (current.find('>'), current.rfind("</string>"))
                {
                    if open < close {
                        let mut new_line = String::new();
                        new_line.push_str(&current[..=open]);
                        new_line.push_str(&crate::translations::escape(&value));
                        new_line.push_str(&current[close..]);
                        lines[index] = new_line;
                        changed += 1;
                    }
                }
            }
            let mut new_text = lines.join("\n");
            if text.ends_with('\n') {
                new_text.push('\n');
            }
            if let Some(doc) = self.tabs.iter_mut().find(|doc| doc.path == path_buf) {
                let old = doc.text.clone();
                let before = doc.caret_state();
                doc.text = new_text;
                let (caret, anchor) = (doc.caret, doc.anchor);
                doc.set_caret(caret, anchor);
                let after = doc.caret_state();
                doc.record_command(&old, before, after);
            } else {
                write_atomically(&path_buf, new_text.as_bytes())
                    .map_err(|e| format!("{path}: {e}"))?;
            }
        }
        self.banner = Some(Banner::Info(format!(
            "Saved {changed} translation value(s)."
        )));
        Ok(())
    }

    /// Main `res/` directory of the active variant.
    fn main_res_dir(&self) -> Option<PathBuf> {
        let variant = self.active_variant()?;
        variant
            .resource_dirs
            .iter()
            .find(|dir| dir.to_string_lossy().replace('\\', "/").contains("src/main"))
            .cloned()
            .or_else(|| variant.resource_dirs.first().cloned())
    }

    /// Open the New Resource dialog in one of its modes: "file", "values" or
    /// "qualified".
    pub fn open_res_create(&mut self, mode: &str) {
        self.res_create_mode = mode.to_string();
        self.res_create_name.clear();
        self.res_create_value.clear();
        self.res_create_qualifiers.clear();
        self.res_create_extension = "xml".to_string();
        self.res_create_kind = "string".to_string();
        self.res_create_dir = "res/values".to_string();
        self.res_create_open = true;
    }

    /// Create the resource described by the dialog.
    pub fn apply_res_create(&mut self) -> Result<(), String> {
        let res_root = self
            .main_res_dir()
            .ok_or_else(|| "Sync the project first.".to_string())?;
        match self.res_create_mode.as_str() {
            "file" => {
                let (path, content) = crate::newresfile::create_plan(
                    &self.res_create_dir,
                    &self.res_create_name,
                    &self.res_create_extension,
                )?;
                // The dialog's dir is relative to res/, so strip its prefix.
                let relative = path.trim_start_matches("res/");
                let target = res_root.join(relative);
                if let Some(parent) = target.parent() {
                    fs::create_dir_all(parent)
                        .map_err(|e| format!("{}: {e}", parent.display()))?;
                }
                fs::write(&target, content).map_err(|e| format!("{}: {e}", target.display()))?;
                self.request_file(&target);
            }
            "values" => {
                let kind = crate::newvalues::parse_kind(&self.res_create_kind)
                    .ok_or_else(|| format!("Unknown value kind {}", self.res_create_kind))?;
                let entry = crate::newvalues::ValueEntry {
                    kind,
                    name: self.res_create_name.clone(),
                    value: self.res_create_value.clone(),
                };
                crate::newvalues::validate_name(&entry.name)?;
                crate::newvalues::validate_value(&entry)?;
                let existing = self
                    .project_source_files()
                    .into_iter()
                    .find(|(path, text)| {
                        let normalized = path.replace('\\', "/");
                        normalized.contains("/res/values")
                            && normalized.ends_with(".xml")
                            && text.contains("<resources")
                    });
                let (target, text) = match existing {
                    Some((path, text)) => (PathBuf::from(path), text),
                    None => (
                        res_root.join("values").join("values.xml"),
                        "<resources>\n</resources>\n".to_string(),
                    ),
                };
                let new_text = crate::newvalues::insert(&text, &entry)?;
                if self.tabs.iter().any(|doc| doc.path == target) {
                    self.replace_active_text(&target, &text, &new_text);
                } else {
                    if let Some(parent) = target.parent() {
                        fs::create_dir_all(parent)
                            .map_err(|e| format!("{}: {e}", parent.display()))?;
                    }
                    fs::write(&target, new_text)
                        .map_err(|e| format!("{}: {e}", target.display()))?;
                    self.request_file(&target);
                }
            }
            "qualified" => {
                let qualifiers: Vec<&str> = self
                    .res_create_qualifiers
                    .split([',', ' '])
                    .map(str::trim)
                    .filter(|qualifier| !qualifier.is_empty())
                    .collect();
                let dir = crate::resqualifier::create_dir(&self.res_create_kind, &qualifiers)?;
                // A bad name or extension must be explained before the file is
                // written: aapt cannot index it and the error would otherwise
                // only show up later during the build.
                crate::resqualifier::validate_file(
                    &self.res_create_name,
                    &self.res_create_extension,
                )?;
                let file = crate::resqualifier::target_file(
                    &dir,
                    &self.res_create_name,
                    &self.res_create_extension,
                );
                let content = crate::resqualifier::initial_content(&dir);
                let target = res_root.join(&file);
                if let Some(parent) = target.parent() {
                    fs::create_dir_all(parent)
                        .map_err(|e| format!("{}: {e}", parent.display()))?;
                }
                fs::write(&target, content).map_err(|e| format!("{}: {e}", target.display()))?;
                self.request_file(&target);
            }
            other => return Err(format!("Unknown mode {other}")),
        }
        self.res_create_open = false;
        Ok(())
    }

    /// Open Extract String Resource for the selection.
    pub fn open_extract_string(&mut self) {
        let key = self
            .doc()
            .map(|doc| {
                let start = doc.caret.min(doc.anchor);
                let end = doc.caret.max(doc.anchor);
                let value: String = doc.text.chars().skip(start).take(end - start).collect();
                crate::extractstring::key_for(&value)
            })
            .unwrap_or_default();
        self.extract_string_key = key;
        self.extract_string_open = true;
    }

    /// Replace the selection with a resource reference and declare it.
    pub fn apply_extract_string(&mut self) -> Result<(), String> {
        let (old, path, start, end) = {
            let Some(doc) = self.doc() else {
                return Ok(());
            };
            (
                doc.text.clone(),
                doc.path.clone(),
                doc.caret.min(doc.anchor),
                doc.caret.max(doc.anchor),
            )
        };
        if start == end {
            return Err("Select the text to extract.".to_string());
        }
        let key = self.extract_string_key.trim().to_string();
        if key.is_empty() {
            return Err("Enter a resource name.".to_string());
        }
        let Some(extraction) = crate::extractstring::extract(&old, start, end, &key) else {
            return Err("Cannot extract that selection.".to_string());
        };
        let mut new: String = old.chars().take(start).collect();
        new.push_str(&extraction.text);
        new.extend(old.chars().skip(end));
        self.replace_active_text(&path, &old, &new);
        // Declare the string in the main source set's strings.xml.
        let res_root = self
            .main_res_dir()
            .ok_or_else(|| "Sync the project first.".to_string())?;
        let strings_path = res_root.join("values").join("strings.xml");
        let strings_text = self
            .tabs
            .iter()
            .find(|doc| doc.path == strings_path)
            .map(|doc| doc.text.clone())
            .or_else(|| fs::read_to_string(&strings_path).ok())
            .unwrap_or_default();
        let declared =
            crate::extractstring::append_declaration(&strings_text, &extraction.declaration);
        if let Some(doc) = self.tabs.iter_mut().find(|doc| doc.path == strings_path) {
            let before_text = doc.text.clone();
            let before = doc.caret_state();
            doc.text = declared;
            let (caret, anchor) = (doc.caret, doc.anchor);
            doc.set_caret(caret, anchor);
            let after = doc.caret_state();
            doc.record_command(&before_text, before, after);
        } else {
            if let Some(parent) = strings_path.parent() {
                fs::create_dir_all(parent)
                    .map_err(|e| format!("{}: {e}", parent.display()))?;
            }
            fs::write(&strings_path, declared)
                .map_err(|e| format!("{}: {e}", strings_path.display()))?;
        }
        self.extract_string_open = false;
        self.banner = Some(Banner::Info(format!("Extracted @string/{key}.")));
        Ok(())
    }

    /// Open the launcher icon generator.
    pub fn open_launcher_icon(&mut self) {
        self.launcher_icon_foreground = "ic_launcher_foreground".to_string();
        self.launcher_icon_background = "ic_launcher_background".to_string();
        self.launcher_icon_color = "#FFFFFF".to_string();
        self.launcher_icon_round = true;
        self.launcher_icon_open = true;
    }

    /// Write the adaptive icon files into the main resource directory.
    pub fn generate_launcher_icon(&mut self) -> Result<(), String> {
        let Some(variant) = self.active_variant().cloned() else {
            return Err("Sync the project first.".to_string());
        };
        // Prefer src/main/res: variant dirs are priority-ordered, and launcher
        // icons belong in the main source set unless overridden on purpose.
        let res_dir = variant
            .resource_dirs
            .iter()
            .find(|dir| dir.to_string_lossy().replace('\\', "/").contains("src/main"))
            .cloned()
            .or_else(|| variant.resource_dirs.first().cloned())
            .ok_or_else(|| "No resource directory for this variant.".to_string())?;
        let files = crate::launchericon::plan_with_legacy(
            self.launcher_icon_foreground.trim(),
            self.launcher_icon_background.trim(),
            self.launcher_icon_color.trim(),
            self.launcher_icon_round,
        );
        let mut written = 0;
        for file in files {
            // IconFile paths are relative to `res/`, which `res_dir` already is.
            let relative = file.path.strip_prefix("res/").unwrap_or(&file.path);
            let path = res_dir.join(relative);
            // Re-running the generator must not stack duplicate declarations.
            let existing = match self.tabs.iter().find(|doc| doc.path == path) {
                Some(doc) => Some(doc.text.clone()),
                None => fs::read_to_string(&path).ok(),
            };
            if existing.as_deref() == Some(file.content.as_str()) {
                continue;
            }
            if let Some(parent) = path.parent() {
                fs::create_dir_all(parent).map_err(|e| format!("{}: {e}", parent.display()))?;
            }
            self.write_source_text(&path, &file.content)?;
            written += 1;
        }
        self.launcher_icon_open = false;
        self.banner = Some(Banner::Info(format!(
            "Wrote {written} launcher icon file(s)."
        )));
        Ok(())
    }

    /// Manifest component jump: `android:name=".MainActivity"` opens the class
    /// named in the manifest. Returns true when it jumped.
    fn goto_manifest_component(&mut self, path: &Path, offset: usize) -> bool {
        if !path.to_string_lossy().ends_with("AndroidManifest.xml") {
            return false;
        }
        let Some(doc) = self.tabs.iter().find(|d| d.path == path) else {
            return false;
        };
        let text = doc.text.clone();
        let line_number = text.chars().take(offset).filter(|c| *c == '\n').count() + 1;
        let Some(line) = text.lines().nth(line_number - 1) else {
            return false;
        };
        let Some(position) = line.find("android:name=") else {
            return false;
        };
        let rest = &line[position + "android:name=".len()..];
        let Some(quote) = rest.chars().next() else {
            return false;
        };
        if quote != '"' && quote != '\'' {
            return false;
        }
        let value: String = rest[1..].chars().take_while(|c| *c != quote).collect();
        if value.is_empty() {
            return false;
        }
        let package = crate::manifestinfo::parse(&text).package;
        let fq = if value.starts_with('.') {
            format!("{package}{value}")
        } else if !value.contains('.') {
            format!("{package}.{value}")
        } else {
            value.clone()
        };
        let short = fq.rsplit('.').next().unwrap_or(&fq).to_string();
        let files = self.active_variant_files();
        let borrowed: Vec<(String, &str)> = files
            .iter()
            .map(|(path, text)| (path.clone(), text.as_str()))
            .collect();
        let index = crate::project_index::ProjectIndex::build(&borrowed);
        let hits = index.query(&short);
        let Some(entry) = hits.iter().find(|entry| entry.name == short) else {
            // The manifest named a component this project has no source for.
            // Stop here with a readable message instead of falling through to
            // an unrelated declaration.
            self.banner = Some(Banner::Error(format!(
                "{fq} is not in this project; no source file to open."
            )));
            return true;
        };
        let target = PathBuf::from(&entry.path);
        let line = entry.line;
        self.open_at_line(&target, line);
        true
    }

    /// Mark the string at the caret as non-translatable.
    pub fn mark_nontranslatable(&mut self) -> Result<(), String> {
        let (old, path, offset) = {
            let Some(doc) = self.doc() else {
                return Ok(());
            };
            (doc.text.clone(), doc.path.clone(), doc.caret)
        };
        let line_number = old.chars().take(offset).filter(|c| *c == '\n').count() + 1;
        let mut lines: Vec<String> = old.lines().map(str::to_string).collect();
        let index = line_number.saturating_sub(1);
        let Some(line) = lines.get(index).cloned() else {
            return Err("No line at the caret.".to_string());
        };
        if !line.contains("<string ") {
            return Err("Place the caret on a <string> entry.".to_string());
        }
        if line.contains("translatable=") {
            return Err("This string already declares translatable.".to_string());
        }
        let Some(position) = line.find("<string ") else {
            return Err("Malformed string entry.".to_string());
        };
        let Some(close) = line[position..].find('>') else {
            return Err("Malformed string entry.".to_string());
        };
        let mut new_line = line.clone();
        new_line.insert_str(position + close, " translatable=\"false\"");
        lines[index] = new_line;
        let mut new_text = lines.join("\n");
        if old.ends_with('\n') {
            new_text.push('\n');
        }
        self.replace_active_text(&path, &old, &new_text);
        self.banner = Some(Banner::Info("Marked non-translatable.".to_string()));
        Ok(())
    }

    /// Themes declared in the project's values files.
    pub fn project_themes(&self) -> Vec<crate::previewtheme::Theme> {
        let mut themes = Vec::new();
        for (path, text) in self.project_source_files() {
            let normalized = path.replace('\\', "/");
            // Night mode swaps in the values-night overlays: a different
            // themed result from the same layout.
            if normalized.contains("values-night") != self.preview_night {
                continue;
            }
            if normalized.ends_with(".xml")
                && normalized.contains("/res/values")
                && text.contains("<style")
            {
                themes.extend(crate::previewtheme::parse_themes(&text));
            }
        }
        themes
    }

    /// Colour table from the project's values files, for theme resolution.
    fn project_colors(&self) -> Vec<(String, String)> {
        let files: Vec<(String, String)> = self
            .project_source_files()
            .into_iter()
            .filter(|(path, _)| {
                path.replace('\\', "/").contains("values-night") == self.preview_night
            })
            .collect();
        Self::color_entries(&files)
    }

    /// Colour table for preview backgrounds: open buffers win over disk.
    fn preview_color_table(&self) -> Vec<(String, String)> {
        self.preview_values_files()
            .iter()
            .flat_map(|(_, text)| Self::color_text_entries(text))
            .collect()
    }

    /// `(name, value)` colour entries in `files`' values XML.
    fn color_entries(files: &[(String, String)]) -> Vec<(String, String)> {
        let mut colors = Vec::new();
        for (path, text) in files {
            let normalized = path.replace('\\', "/");
            if !normalized.ends_with(".xml") || !normalized.contains("/res/values") {
                continue;
            }
            colors.extend(Self::color_text_entries(text));
        }
        colors
    }

    /// `(name, value)` colour entries in one values XML text.
    fn color_text_entries(text: &str) -> Vec<(String, String)> {
        let mut colors = Vec::new();
        for line in text.lines() {
            let trimmed = line.trim();
            if !trimmed.starts_with("<color ") {
                continue;
            }
            let Some(name) = attribute_value(trimmed, "name") else {
                continue;
            };
            let (Some(start), Some(end)) = (trimmed.find('>'), trimmed.rfind("</color>")) else {
                continue;
            };
            if start < end {
                colors.push((name, trimmed[start + 1..end].trim().to_string()));
            }
        }
        colors
    }

    /// Background colour of the selected preview theme, when it resolves.
    ///
    /// Follows the theme chain: an explicit `windowBackground` wins, then
    /// `colorBackground`, and `?attr/...` references are resolved through the
    /// parent chain with cycle protection.
    pub fn preview_background(&self) -> Option<String> {
        if self.preview_theme.is_empty() {
            return None;
        }
        let themes = self.project_themes();
        let colors = self.project_colors();
        crate::previewtheme::background_color(&themes, &self.preview_theme, &colors)
    }

    /// Background actually painted for `params`, or `None` when hidden.
    ///
    /// Honours `showBackground`, resolves `@color/...` against the project's
    /// colour table (open buffers win) and falls back to the selected theme's
    /// background. This is the parameter-aware companion of
    /// [`Self::preview_background`], whose theme-only API stays unchanged.
    pub fn preview_painted_background(
        &self,
        params: &[(String, String)],
    ) -> Option<(u8, u8, u8)> {
        let theme_background = self
            .compose_theme_background
            .clone()
            .or_else(|| self.preview_background())
            .and_then(|value| crate::previewbackground::parse_color(&value));
        crate::previewbackground::effective_with(
            params,
            &self.preview_color_table(),
            theme_background,
        )
    }

    /// Open the guidelines dialog for the active layout.
    pub fn open_guidelines(&mut self) {
        self.guidelines = self
            .doc()
            .map(|doc| crate::guidelines::parse(&doc.text))
            .unwrap_or_default();
        self.guideline_id = "guideline".to_string();
        self.guideline_orientation = "vertical".to_string();
        self.guideline_position = "50%".to_string();
        self.guidelines_open = true;
    }

    /// Insert a Guideline element into the active layout XML.
    pub fn add_guideline(&mut self) -> Result<(), String> {
        let guideline = crate::guidelines::Guideline {
            id: self.guideline_id.trim().to_string(),
            orientation: self.guideline_orientation.trim().to_string(),
            position: self.guideline_position.trim().to_string(),
        };
        if guideline.id.is_empty()
            || guideline.orientation.is_empty()
            || guideline.position.is_empty()
        {
            return Err("Id, orientation and position are required.".to_string());
        }
        let (old, path) = {
            let Some(doc) = self.doc() else {
                return Ok(());
            };
            (doc.text.clone(), doc.path.clone())
        };
        // The module inserts as the last child of the root, keeping the
        // document's own indentation and line ending.
        let new_text = crate::guidelines::insert_guideline(&old, &guideline);
        if new_text == old {
            return Err("No root element found.".to_string());
        }
        self.replace_active_text(&path, &old, &new_text);
        self.guidelines = crate::guidelines::parse(&new_text);
        Ok(())
    }

    /// Insert a widget from the palette under the selected layout element.
    ///
    /// The parent is the current tree/canvas selection, the element under the
    /// caret when nothing is selected, or the root as a last resort.
    /// [`crate::layout_editor::insert_widget`] writes the child XML with a
    /// persisted canvas [`crate::layout_editor::Placement`], so the rectangle
    /// can be read back with [`crate::layout_editor::load`]. The edit is one
    /// undo step and the new widget becomes the selection.
    pub fn insert_widget(&mut self, tag: &str) -> Result<(), String> {
        let Some(widget) = crate::widgetpalette::catalog()
            .into_iter()
            .find(|widget| widget.tag == tag)
        else {
            return Err(format!("Unknown widget {tag}"));
        };
        let (old, path) = {
            let Some(doc) = self.doc() else {
                return Ok(());
            };
            (doc.text.clone(), doc.path.clone())
        };
        let caret = self.doc().map(|doc| doc.caret).unwrap_or(0);
        self.refresh_layout_elements();
        let parent_start = {
            let elements = self.layout_editor.elements();
            let index = self
                .layout_editor
                .selected_index()
                .or_else(|| crate::layout_editor::xml_to_tree(elements, caret))
                .or(if elements.is_empty() { None } else { Some(0) });
            let Some(index) = index else {
                return Err("Open a layout file first.".to_string());
            };
            elements[index].start
        };
        // Default rectangle on the design canvas, in dp. Containers start
        // larger because they are meant to hold other views.
        let (width, height) = match widget.group.as_str() {
            "Layouts" | "Containers" => (240.0, 240.0),
            _ => (120.0, 48.0),
        };
        let placement = crate::layout_editor::Placement {
            element: parent_start,
            x: 0.0,
            y: 0.0,
            width,
            height,
        };
        let Some((placed, child_start)) =
            crate::layout_editor::insert_widget(&old, parent_start, &widget.tag, &placement)
        else {
            return Err("Could not place the widget in that element.".to_string());
        };
        let assigned = crate::xmlattr::assign_id(&placed, child_start, &widget.tag)
            .ok_or_else(|| "Could not assign an id to the new widget.".to_string())?;
        self.replace_active_text(&path, &old, &assigned.xml);
        self.refresh_layout_elements();
        if let Some(index) = self
            .layout_editor
            .elements()
            .iter()
            .position(|element| element.start == child_start)
        {
            self.select_layout_element(index);
        }
        Ok(())
    }

    /// Collect render failures from the last run log and from inflating the
    /// active layout preview.
    pub fn open_render_failures(&mut self) {
        let text = self
            .run
            .as_ref()
            .map(|run| run.log.text())
            .unwrap_or_default();
        let mut failures = crate::renderfailure::parse_log(&text);
        // The preview has its own error stream: inflate the open XML buffer
        // against the classes the project and the platform actually provide.
        if let Some(xml) = self
            .doc()
            .filter(|doc| doc.extension() == "xml")
            .map(|doc| doc.text.clone())
        {
            let known = self.preview_known_classes(&xml);
            failures.extend(crate::renderfailure::inflate_simulate(&xml, &known));
        }
        self.render_failures = crate::renderfailure::dedupe(&failures);
        if self.render_failures.is_empty() {
            self.banner = Some(Banner::Info(
                "No layout inflation failures in the last run.".to_string(),
            ));
            return;
        }
        self.render_failures_open = true;
    }

    /// Class names the layout preview treats as known when inflating `xml`.
    ///
    /// A bare widget name (`Button`, `include`, `item`) is trusted because it
    /// is normally a framework class and there is no `android.jar` inventory
    /// here. A fully qualified tag outside the project's own packages is
    /// trusted for the same reason: third-party libraries are not indexed. A
    /// qualified tag inside an app package is only known when the project
    /// declares that class, so a typo in an app view is reported.
    fn preview_known_classes(&self, xml: &str) -> Vec<String> {
        let files = self.active_variant_files();
        let borrowed: Vec<(String, &str)> = files
            .iter()
            .map(|(path, text)| (path.clone(), text.as_str()))
            .collect();
        let index = crate::project_index::ProjectIndex::build(&borrowed);
        let mut packages: Vec<String> = files
            .iter()
            .filter_map(|(_, text)| crate::resources::package_of(text))
            .collect();
        packages.sort();
        packages.dedup();

        let mut known = Vec::new();
        for element in crate::xmlattr::elements(xml) {
            let tag = element.tag;
            let Some((package, simple)) = tag.rsplit_once('.') else {
                known.push(tag);
                continue;
            };
            let ours = packages
                .iter()
                .any(|own| package == own || package.starts_with(&format!("{own}.")));
            if !ours || index.query(simple).iter().any(|entry| entry.name == simple) {
                known.push(tag);
            }
        }
        known
    }

    /// Jump to the class or resource of one failure.
    pub fn open_render_failure(&mut self, index: usize) -> Result<(), String> {
        let Some(failure) = self.render_failures.get(index).cloned() else {
            return Ok(());
        };
        if let Some(class) = &failure.class {
            let short = class.rsplit('.').next().unwrap_or(class).to_string();
            let files = self.active_variant_files();
            let borrowed: Vec<(String, &str)> = files
                .iter()
                .map(|(path, text)| (path.clone(), text.as_str()))
                .collect();
            let index = crate::project_index::ProjectIndex::build(&borrowed);
            if let Some(entry) = index.query(&short).into_iter().find(|entry| entry.name == short)
            {
                let path = PathBuf::from(&entry.path);
                let line = entry.line;
                self.open_at_line(&path, line);
                return Ok(());
            }
            return Err(format!("{class} is not in this project."));
        }
        if let Some(resource) = &failure.resource {
            if let Some(name) = resource.strip_prefix("@string/") {
                let Some(variant) = self.active_variant().cloned() else {
                    return Err("Sync the project first.".to_string());
                };
                let model = match &self.sync {
                    SyncState::Ready { model, .. } => model.clone(),
                    _ => return Err("Sync the project first.".to_string()),
                };
                match crate::resources::resolve_string(&model, &variant, name) {
                    crate::resources::Resolution::Found(declaration) => {
                        self.open_declaration(&declaration);
                        return Ok(());
                    }
                    crate::resources::Resolution::Ambiguous(candidates) => {
                        let message = format!(
                            "{resource} has {} matching declaration(s); open one from the resource browser.",
                            candidates.len()
                        );
                        self.banner = Some(Banner::Error(message.clone()));
                        return Err(message);
                    }
                    crate::resources::Resolution::Missing => {
                        let message = format!("{resource} is not declared in this variant.");
                        self.banner = Some(Banner::Error(message.clone()));
                        return Err(message);
                    }
                }
            }
            let message = if resource.starts_with('@') {
                format!("{resource} is not a string resource this variant can resolve.")
            } else {
                format!("Resource ID {resource} cannot be mapped to a source file.")
            };
            self.banner = Some(Banner::Error(message.clone()));
            return Err(message);
        }
        Err("This failure has no jump target.".to_string())
    }

    /// Collect @Preview targets from the project's Kotlin files. Multipreview
    /// annotations expand to one target per configuration.
    pub fn open_compose_preview(&mut self) {
        let files: Vec<(String, String)> = self
            .project_source_files()
            .into_iter()
            .filter(|(path, _)| path.ends_with(".kt"))
            .map(|(path, disk_text)| {
                // An unsaved buffer is the source the user sees: never discover
                // previews from a stale disk copy.
                let text = self
                    .tabs
                    .iter()
                    .find(|doc| doc.path.display().to_string() == path)
                    .map(|doc| doc.text.clone())
                    .unwrap_or(disk_text);
                (path, text)
            })
            .collect();
        // Definitions from every project file: an imported multipreview
        // annotation expands like one declared next to its use.
        let customs = crate::multipreview::collect_customs(&files);
        let variants = crate::multipreview::collect_variants(&files);

        let mut targets = Vec::new();
        for (path, text) in &files {
            for target in crate::composepreview::targets(path, text) {
                let configs = crate::multipreview::expand(
                    &target.annotation.name,
                    &target.annotation.params,
                    &customs,
                );
                if configs.len() <= 1 {
                    targets.push(target);
                } else {
                    for config in configs {
                        targets.push(crate::composepreview::PreviewTarget {
                            function: target.function.clone(),
                            path: target.path.clone(),
                            line: target.line,
                            annotation: crate::composepreview::PreviewAnnotation {
                                name: config.name.clone(),
                                params: config.params.clone(),
                            },
                        });
                    }
                }
            }
            targets.extend(Self::custom_preview_targets(path, text, &variants));
        }
        self.compose_targets = targets;
        self.compose_selected = None;
        self.compose_states.clear();
        self.compose_states_initial.clear();
        self.compose_recompositions = 0;
        self.compose_samples.clear();
        self.compose_cases.clear();
        self.compose_render_request = None;
        self.compose_preview_open = true;
    }

    /// Targets for custom multipreview uses, expanded project-wide.
    ///
    /// The custom annotation is rewritten to `@Preview` so the existing
    /// scanner finds the composable it decorates; the real name is then
    /// expanded against every definition variant, keeping each preview.
    fn custom_preview_targets(
        path: &str,
        text: &str,
        variants: &[(String, Vec<(String, String)>)],
    ) -> Vec<crate::composepreview::PreviewTarget> {
        let names: Vec<&str> = variants.iter().map(|(name, _)| name.as_str()).collect();
        if names.is_empty() {
            return Vec::new();
        }
        let mut rewritten = String::with_capacity(text.len());
        let mut custom_by_line: Vec<Option<String>> = Vec::new();
        for line in text.lines() {
            let mut replaced = line.to_string();
            let mut custom = None;
            let trimmed = line.trim_start();
            if let Some(rest) = trimmed.strip_prefix('@') {
                let end = rest
                    .find(|ch: char| ch == '(' || ch.is_whitespace())
                    .unwrap_or(rest.len());
                let name = &rest[..end];
                if names.contains(&name) {
                    if let Some(position) = line.find(&format!("@{name}")) {
                        replaced.replace_range(position..position + name.len() + 1, "@Preview");
                        custom = Some(name.to_string());
                    }
                }
            }
            custom_by_line.push(custom);
            rewritten.push_str(&replaced);
            rewritten.push('\n');
        }
        let mut targets = Vec::new();
        for target in crate::composepreview::targets(path, &rewritten) {
            let Some(custom) = custom_by_line
                .get(target.line.saturating_sub(1))
                .and_then(|name| name.clone())
            else {
                continue;
            };
            for config in
                crate::multipreview::expand(&custom, &target.annotation.params, variants)
            {
                targets.push(crate::composepreview::PreviewTarget {
                    function: target.function.clone(),
                    path: target.path.clone(),
                    line: target.line,
                    annotation: crate::composepreview::PreviewAnnotation {
                        name: config.name,
                        params: config.params,
                    },
                });
            }
        }
        targets
    }

    /// `@PreviewParameter` providers declared anywhere in the project.
    ///
    /// A provider is a top-level class, so it may live in another file than
    /// the preview that uses it. Open buffers win over their disk copies and
    /// the first declaration of a name wins.
    fn preview_parameter_providers(&self) -> Vec<crate::previewparams::ParameterProvider> {
        let mut providers: Vec<crate::previewparams::ParameterProvider> = Vec::new();
        for (path, text) in self.preview_project_files() {
            if !path.ends_with(".kt") {
                continue;
            }
            for provider in crate::previewparams::parse(&text) {
                if !providers
                    .iter()
                    .any(|known| known.name == provider.name)
                {
                    providers.push(provider);
                }
            }
        }
        providers
    }

    /// Project files with open buffers winning over their disk copies.
    fn preview_project_files(&self) -> Vec<(String, String)> {
        self.project_source_files()
            .into_iter()
            .map(|(path, disk_text)| {
                let text = self
                    .tabs
                    .iter()
                    .find(|doc| doc.path.display().to_string() == path)
                    .map(|doc| doc.text.clone())
                    .unwrap_or(disk_text);
                (path, text)
            })
            .collect()
    }

    /// Update the preview compile state from build/test output.
    ///
    /// Only error diagnostics for the active file count; another file's error
    /// leaves the active preview alone. An empty error list means a successful
    /// rebuild: the stale marker clears and, when the preview is open, the
    /// targets are re-expanded from the current sources.
    pub fn note_build_output(&mut self, output: &str) {
        let Some(path) = self.doc().map(|doc| doc.path.clone()) else {
            return;
        };
        let errors: Vec<String> = crate::buildoutput::diagnostics(output)
            .into_iter()
            .filter(|diagnostic| diagnostic.severity.eq_ignore_ascii_case("error"))
            .filter(|diagnostic| diagnostic_for_path(&diagnostic.path, &path))
            .map(|diagnostic| {
                format!(
                    "{}:{}: {}",
                    diagnostic.path, diagnostic.line, diagnostic.message
                )
            })
            .collect();
        self.note_compile_errors(&errors);
    }

    /// Apply one error list to the preview state.
    ///
    /// Errors keep the last good targets visible but mark them stale; an
    /// empty list is a repair and refreshes them.
    pub fn note_compile_errors(&mut self, errors: &[String]) {
        if errors.is_empty() {
            self.compile_state = crate::refreshaftererror::after_repair(&self.compile_state);
            if self.compose_preview_open {
                self.open_compose_preview();
            }
        } else {
            self.compile_state.errors = errors.to_vec();
            self.compile_state = crate::refreshaftererror::after_error(&self.compile_state);
        }
    }

    /// Stale/refreshed preview line for the dialog header.
    pub fn preview_compile_summary(&self) -> String {
        crate::refreshaftererror::summary(&self.compile_state)
    }

    /// The live text of a file: an opened buffer wins over the disk copy.
    fn compose_target_text(&self, path: &str) -> String {
        self.tabs
            .iter()
            .find(|doc| doc.path.display().to_string() == path)
            .map(|doc| doc.text.clone())
            .or_else(|| {
                self.project_source_files()
                    .into_iter()
                    .find(|(candidate, _)| candidate == path)
                    .map(|(_, text)| text)
            })
            .unwrap_or_default()
    }

    /// Select a preview target and load its remembered state and samples.
    pub fn select_compose_target(&mut self, index: usize) {
        let providers = self.preview_parameter_providers();
        let Some(target) = self.compose_targets.get(index).cloned() else {
            return;
        };
        let path = target.path.clone();
        let line = target.line;
        let function = target.function.clone();
        let params = target.annotation.params.clone();
        let text = self.compose_target_text(&path);
        let states = crate::composeinteract::remembered_states(&text);
        self.compose_states_initial = crate::composeinteract::reset(&states);
        self.compose_states = states;
        self.compose_recompositions = 0;
        // @PreviewParameter lives next to the function, not in @Preview.
        let around = text
            .lines()
            .skip(line.saturating_sub(1))
            .take(12)
            .collect::<Vec<_>>()
            .join("\n");
        self.compose_cases = crate::previewparams::cases(&function, &around, &providers);
        // Compatibility mirror for the existing dialog field.
        self.compose_samples = self
            .compose_cases
            .iter()
            .map(crate::previewparams::case_label)
            .collect();
        self.compose_selected = Some(index);

        // The preview's uiMode drives the values-night overlays, so a night
        // target resolves the dark theme and night strings. The render
        // request is the single source for that mode.
        let files = self.preview_project_files();
        let request = crate::composepreview::render_request(&target, &files);
        self.preview_night = request.ui_mode == "night";

        let theme = params
            .iter()
            .find(|(key, _)| key.trim() == "theme")
            .map(|(_, value)| value.trim().trim_matches('"').to_string())
            .filter(|value| !value.is_empty());
        self.compose_theme_background = theme.and_then(|theme| {
            let themes = self.project_themes();
            let colors = self.project_colors();
            crate::previewtheme::background_color(&themes, &theme, &colors)
        });

        // Resolve the string resources the preview references for its locale.
        let locale = crate::previewlocale::locale_of(&params);
        let table = self.preview_string_table();
        self.compose_strings = crate::previewlocale::string_references(&text)
            .into_iter()
            .map(|key| {
                let value =
                    crate::previewlocale::resolve(&key, locale.as_deref().unwrap_or(""), &table);
                format!("{key}={value}")
            })
            .collect();
        // The render request resolves each referenced resource for this
        // target's mode, so a night target shows the values-night string.
        for resource in request
            .resources
            .iter()
            .filter(|resource| resource.kind == "string")
        {
            let Some(value) = &resource.value else {
                continue;
            };
            let entry = format!("{}={value}", resource.name);
            match self
                .compose_strings
                .iter_mut()
                .find(|line| line.split('=').next() == Some(resource.name.as_str()))
            {
                Some(slot) => *slot = entry,
                None => self.compose_strings.push(entry),
            }
        }
        self.compose_render_request = Some(request);

        // Show how the first text sample wraps at the requested font scale.
        self.compose_layout = match crate::fontscale::sample_text(&text) {
            Some(sample) => {
                let (width, height) = crate::previewdims::of(&params, (360, 640));
                let orientation = if width > height {
                    "landscape"
                } else {
                    "portrait"
                };
                let insets = crate::previewsystemui::insets(&params, orientation);
                let content = crate::previewsystemui::content_bounds((width, height), &insets);
                // Bridge the annotation's fontScale to a real wrap estimate:
                // the preview width in px, the preview font size, and the
                // target's own parameters.
                let block = crate::fontscale::preview_block(
                    &sample,
                    content.0 as f32,
                    14.0,
                    &params,
                    1.2,
                );
                format!(
                    "\"{sample}\": {} line(s), {:.0}px at {:.1}x",
                    block.lines.len(),
                    block.height_px,
                    crate::fontscale::of(&params)
                )
            }
            None => String::new(),
        };
    }

    /// Project `values*` resource files as `(folder, text)` pairs.
    ///
    /// Buffers win over disk, and the folder name keeps its locale qualifier
    /// (`values-de`) so locale resolution can report the origin.
    fn preview_values_files(&self) -> Vec<(String, String)> {
        self.preview_project_files()
            .into_iter()
            .filter_map(|(path, text)| {
                let normalized = path.replace('\\', "/");
                if !normalized.ends_with(".xml") || !normalized.contains("/res/values") {
                    return None;
                }
                let folder = normalized.rsplit('/').nth(1)?.to_string();
                Some((folder, text))
            })
            .collect()
    }

    /// Locale-aware string table from the project's values resources.
    fn preview_string_table(&self) -> Vec<(String, String, String)> {
        let mut table = Vec::new();
        for (path, text) in self.project_source_files() {
            let normalized = path.replace('\\', "/");
            if !normalized.ends_with("strings.xml") || !normalized.contains("/res/values") {
                continue;
            }
            let folder = normalized.rsplit('/').nth(1).unwrap_or("values");
            table.extend(crate::previewlocale::strings_from_values(folder, &text));
        }
        table
    }

    /// The live composition of the selected Compose preview.
    pub fn compose_composition(&self) -> crate::composeinteract::Composition {
        crate::composeinteract::Composition {
            states: self.compose_states.clone(),
            recompositions: self.compose_recompositions,
        }
    }

    /// Store a composition returned by the interaction model.
    fn store_compose_composition(&mut self, composition: crate::composeinteract::Composition) {
        self.compose_states = composition.states;
        self.compose_recompositions = composition.recompositions;
    }

    /// Deliver a click to one remembered state, like tapping the preview.
    ///
    /// Booleans flip and integers count up; text states ignore a click. Only a
    /// delivered gesture counts as a recomposition.
    pub fn toggle_compose_state(&mut self, index: usize) {
        let Some(state) = self.compose_states.get(index).cloned() else {
            return;
        };
        let composition = self.compose_composition();
        let next = crate::composeinteract::dispatch(
            &composition,
            &crate::composeinteract::Gesture::Click(state.name),
        );
        self.store_compose_composition(next);
    }

    /// Write a value into one remembered state (typing, slider, switch).
    ///
    /// An equal value delivers nothing, matching Compose's invalidation.
    pub fn set_compose_state_value(&mut self, index: usize, value: &str) {
        let Some(state) = self.compose_states.get(index).cloned() else {
            return;
        };
        let composition = self.compose_composition();
        let next = crate::composeinteract::dispatch(
            &composition,
            &crate::composeinteract::Gesture::Set {
                name: state.name,
                value: value.to_string(),
            },
        );
        self.store_compose_composition(next);
    }

    /// Reset every state to its pristine baseline as one recomposition.
    pub fn reset_compose_states(&mut self) {
        let composition = self.compose_composition();
        let next = crate::composeinteract::reset_composition(
            &composition,
            &self.compose_states_initial,
        );
        self.store_compose_composition(next);
    }

    /// Open one preview target's source.
    pub fn open_compose_target(&mut self, index: usize) {
        if let Some(target) = self.compose_targets.get(index) {
            let path = PathBuf::from(&target.path);
            let line = target.line;
            self.open_at_line(&path, line);
        }
        self.compose_preview_open = false;
    }

    /// Collect animateFloatAsState animations from the active file.
    pub fn open_compose_animations(&mut self) {
        self.compose_animations = self
            .doc()
            .map(|doc| crate::composeanim::parse(&doc.text))
            .unwrap_or_default();
        self.compose_animations_open = true;
    }

    /// Patches between the saved file and the buffer, for Live Edit.
    ///
    /// Also plans the device commands for the selected target and stores them
    /// on Studio. Nothing is spawned here: [`Self::apply_live_edit`] is the
    /// explicit action. A declaration or import edit is refused with the
    /// module's reason and leaves no commands behind.
    pub fn live_edit_patches(&mut self) -> Vec<crate::liveedit::Patch> {
        self.live_edit_commands.clear();
        self.live_edit_error = None;
        let Some(doc) = self.doc() else {
            return Vec::new();
        };
        let path = doc.path.display().to_string();
        let new = doc.text.clone();
        let old = fs::read_to_string(&doc.path).unwrap_or_default();
        let patches = crate::liveedit::diff(&path, &old, &new);
        if patches.is_empty() {
            return patches;
        }
        let target = match self.live_edit_target() {
            Ok(target) => target,
            Err(message) => {
                self.live_edit_error = Some(message);
                return patches;
            }
        };
        match crate::liveedit::plan_edit(&path, &old, &new, &target) {
            Ok(commands) => self.live_edit_commands = commands,
            Err(reason) => self.live_edit_error = Some(reason),
        }
        patches
    }

    /// Device target for Live Edit from the selected device and run config.
    fn live_edit_target(&self) -> Result<crate::liveedit::DeviceTarget, String> {
        let serial = self
            .selected_device
            .clone()
            .ok_or_else(|| "Select a device first.".to_string())?;
        let config = self
            .configs
            .get(self.selected_config)
            .ok_or_else(|| "No run configuration; sync the project.".to_string())?;
        let process = if config.application_id.is_empty() {
            config.module.trim_start_matches(':').to_string()
        } else {
            config.application_id.clone()
        };
        let debuggable = self
            .active_variant()
            .map(|variant| variant.build_type.eq_ignore_ascii_case("debug"))
            .unwrap_or_else(|| config.variant.to_ascii_lowercase().contains("debug"));
        Ok(crate::liveedit::DeviceTarget {
            serial,
            process,
            debuggable,
        })
    }

    /// Run the planned Live Edit commands on the selected device.
    ///
    /// This is the only place Live Edit spawns anything, and it refuses without
    /// a selected device or a stored plan. Each command runs in a hidden
    /// window; the device output is checked with [`crate::liveedit::verify`].
    pub fn apply_live_edit(&mut self) -> Result<(), String> {
        if self.selected_device.is_none() {
            return Err("Select a device first.".to_string());
        }
        if self.live_edit_commands.is_empty() {
            return Err(self
                .live_edit_error
                .clone()
                .unwrap_or_else(|| "No Live Edit plan to run.".to_string()));
        }
        let commands = self.live_edit_commands.clone();
        let mut log = String::new();
        for command in &commands {
            let mut process = if cfg!(windows) {
                let mut process = Command::new("cmd.exe");
                process.arg("/C").arg(command);
                process
            } else {
                let mut process = Command::new("sh");
                process.arg("-c").arg(command);
                process
            };
            crate::processext::hide_window(&mut process);
            let output = process
                .stdin(Stdio::null())
                .output()
                .map_err(|e| format!("Could not run `{command}`: {e}"))?;
            log.push_str(&format!("$ {command}\n"));
            log.push_str(&String::from_utf8_lossy(&output.stdout));
            log.push_str(&String::from_utf8_lossy(&output.stderr));
            if !output.status.success() {
                log.push_str("error: command failed\n");
            }
        }
        let verified = crate::liveedit::verify(&commands, &log);
        if verified.len() == commands.len() {
            self.banner = Some(Banner::Info(format!(
                "Live Edit applied: {} command(s) verified.",
                verified.len()
            )));
            Ok(())
        } else {
            Err(format!(
                "Live Edit: {}/{} command(s) verified.",
                verified.len(),
                commands.len()
            ))
        }
    }

    /// Build the Run Preview deployment plan for one target. Executing it needs
    /// a device, so the plan is shown instead of spawned.
    pub fn plan_preview_run(&mut self, index: usize) {
        let Some(target) = self.compose_targets.get(index) else {
            return;
        };
        let function = target.function.clone();
        let Some(variant) = self.active_variant().cloned() else {
            self.banner = Some(Banner::Error("Sync the project first.".to_string()));
            return;
        };
        let application_id = variant.application_id.clone();
        let activity = crate::runpreview::activity_name(&application_id);
        let serial = self
            .selected_device
            .clone()
            .unwrap_or_else(|| "emulator-5554".to_string());
        self.preview_run_plan = Some(crate::runpreview::plan(
            &variant.module_path,
            &variant.name,
            &application_id,
            &activity,
            &function,
            &serial,
        ));
        self.preview_run_open = true;
    }

    /// Check the active document for accessibility and layout issues.
    ///
    /// Layout XML goes through the element rules; Kotlin source is parsed into
    /// a Compose semantics tree and checked the way a rendered preview would
    /// be, which is the closest the static checker gets without a renderer.
    pub fn run_ui_check(&mut self) {
        let text = self.doc().map(|doc| doc.text.clone()).unwrap_or_default();
        let kotlin = self.doc().map(|doc| doc.extension() == "kt").unwrap_or(false);
        let issues = if kotlin {
            // Check the selected target the way the preview would render it:
            // its surface, its font scale and the resources it resolved. A
            // target from another file is ignored.
            let active = self.doc().map(|doc| doc.path.display().to_string());
            let target = self
                .compose_selected
                .and_then(|index| self.compose_targets.get(index))
                .filter(|target| Some(&target.path) == active.as_ref())
                .cloned();
            let has_target = target.is_some();
            let params = target
                .as_ref()
                .map(|target| target.annotation.params.clone())
                .unwrap_or_default();
            let request = if has_target {
                self.compose_render_request.clone()
            } else {
                None
            };
            let resources: Vec<(String, String)> = request
                .as_ref()
                .map(|request| {
                    request
                        .resources
                        .iter()
                        .filter(|resource| resource.kind == "string")
                        .filter_map(|resource| {
                            resource
                                .value
                                .clone()
                                .map(|value| (resource.name.clone(), value))
                        })
                        .collect()
                })
                .unwrap_or_default();
            let (width_dp, height_dp) = request
                .as_ref()
                .map(|request| (request.width, request.height))
                .unwrap_or((360, 640));
            crate::uicheck::check_preview(
                &text,
                &resources,
                &crate::uicheck::PreviewConfig {
                    width_dp,
                    height_dp,
                    font_scale: crate::fontscale::of(&params),
                },
            )
        } else {
            crate::uicheck::check(&text)
        };
        self.ui_check_summary = crate::uicheck::summary(&issues);
        self.ui_check_issues = issues;
        self.ui_check_open = true;
    }

    /// Attribute recompositions and skips from the last run log.
    pub fn open_recomposition(&mut self) {
        let text = self
            .run
            .as_ref()
            .map(|run| run.log.text())
            .unwrap_or_default();
        let counters = crate::recomposition::parse(&text);
        // The live tree comes from the open composable source; counters are
        // attributed to it so the dialog shows the same order the tree does.
        let source = self.doc().map(|doc| doc.text.clone()).unwrap_or_default();
        let tree = crate::recomposition::source_tree(&source);
        let attribution = crate::recomposition::attribute(&counters, &tree);
        // Flat list kept for existing callers; rows carry the tree order.
        self.recompositions = crate::recomposition::ordered(&attribution)
            .into_iter()
            .cloned()
            .collect();
        self.recomposition_rows = crate::recomposition::source_rows(&source, &counters);
        self.recomposition_summary = format!(
            "{} - {}",
            crate::recomposition::summary(&self.recompositions),
            crate::recomposition::coverage(&attribution)
        );
        if self.recompositions.is_empty() {
            self.banner = Some(Banner::Info(
                "No recomposition lines in the last run.".to_string(),
            ));
            return;
        }
        self.recomposition_open = true;
    }

    /// Tree-ordered `TreeRow` labels for the recomposition dialog.
    pub fn recomposition_labels(&self) -> Vec<String> {
        self.recomposition_rows
            .iter()
            .map(|row| row.label())
            .collect()
    }

    /// Configuration lines of one preview target, as the renderer would see it.
    pub fn compose_config(&self, index: usize) -> Vec<String> {
        let Some(target) = self.compose_targets.get(index) else {
            return Vec::new();
        };
        let params = &target.annotation.params;
        let source = self.compose_target_text(&target.path);
        let (width, height) = crate::previewdims::of(params, (360, 640));
        let orientation = if width > height { "landscape" } else { "portrait" };
        let insets = crate::previewsystemui::insets(params, orientation);
        let locale = crate::previewlocale::locale_of(params);
        let content = crate::previewsystemui::content_bounds((width, height), &insets);
        // One render request per target: its uiMode is what the night half of
        // @PreviewLightDark reports, even when the use site says "normal".
        let request = match &self.compose_render_request {
            Some(request) if self.compose_selected == Some(index) => request.clone(),
            _ => crate::composepreview::render_request(target, &self.preview_project_files()),
        };
        let mode = request.ui_mode.clone();
        let background = match self.preview_painted_background(params) {
            Some((red, green, blue)) => {
                format!("background: #{red:02X}{green:02X}{blue:02X}")
            }
            None => "background: hidden".to_string(),
        };
        let mut lines = vec![
            format!("size: {}", crate::previewdims::label((width, height))),
            format!(
                "locale: {} ({})",
                crate::previewlocale::label(locale.as_deref()),
                crate::previewlocale::text_direction(locale.as_deref().unwrap_or("en"))
            ),
            format!("font scale: {}", crate::fontscale::of(params)),
            format!("ui mode: {mode}"),
            background,
            crate::previewsystemui::describe(&insets),
            format!("content: {} x {} dp", content.0, content.1),
        ];
        // Resolve the target's string references for the annotation locale,
        // naming the locale that supplied each text.
        let values = self.preview_values_files();
        for resolved in crate::previewlocale::resolve_for_preview(&params, &source, &values) {
            lines.push(match (&resolved.text, &resolved.origin) {
                (Some(text), Some(origin)) => {
                    format!("string {} = {text} ({origin})", resolved.key)
                }
                _ => format!("string {} = <missing>", resolved.key),
            });
        }
        if !self.compose_strings.is_empty() {
            lines.push(format!("strings: {}", self.compose_strings.join(", ")));
        }
        if !self.compose_layout.is_empty() {
            lines.push(format!("text: {}", self.compose_layout));
        }
        lines
    }

    /// Open the Device Tools window.
    pub fn open_device_tools(&mut self) {
        self.device_tools_open = true;
    }

    /// Sign in to the provider with the dialog's ticket.
    pub fn sign_in_remote_device(&mut self) -> Result<(), String> {
        self.remote_session.sign_in(&self.remote_ticket)
    }

    /// Reserve a remote device from the dialog fields.
    ///
    /// The ticket field is the sign-in credential: a reservation without a
    /// signed-in session signs in first, so an empty ticket is refused before
    /// any provider call. A repeated request returns the device already held.
    pub fn reserve_remote_device(&mut self) -> Result<(), String> {
        if !self.remote_session.signed_in() {
            self.remote_session.sign_in(&self.remote_ticket)?;
        }
        let device = self
            .remote_session
            .reserve(&self.remote_provider, &self.remote_model)?;
        self.remote_devices = self.remote_session.devices().to_vec();
        self.banner = Some(Banner::Info(crate::remotedevice::connect_hint(&device)));
        Ok(())
    }

    /// Release one reserved remote device, returning its release command.
    ///
    /// A second release of the same row reports an error in the banner and
    /// returns no command, so nothing is given back twice.
    pub fn release_remote_device(&mut self, index: usize) -> String {
        let Some(device) = self.remote_devices.get(index).cloned() else {
            self.banner = Some(Banner::Error(format!("No remote device at row {index}.")));
            return String::new();
        };
        match self.remote_session.release(&device.id) {
            Ok(released) => {
                self.remote_devices = self.remote_session.devices().to_vec();
                crate::remotedevice::release_command(&released)
            }
            Err(message) => {
                self.banner = Some(Banner::Error(message));
                String::new()
            }
        }
    }

    /// Sign out, returning every device the session still held.
    pub fn sign_out_remote_device(&mut self) -> Vec<crate::remotedevice::RemoteDevice> {
        let released = self.remote_session.sign_out();
        self.remote_devices.clear();
        released
    }

    /// Parse pasted `adb emu avd snapshot list` output.
    pub fn load_snapshots(&mut self) {
        self.snapshots =
            crate::emulatorsnapshot::parse_snapshots(&self.snapshot_output, &self.snapshot_avd);
        if self.snapshots.is_empty() {
            self.banner = Some(Banner::Info("No snapshots parsed.".to_string()));
        }
    }

    /// Save or restore the named snapshot on the selected emulator.
    ///
    /// Refuses a non-emulator serial or an empty name before running anything.
    /// The emulator console answer is parsed so the dialog shows `OK` or the
    /// `KO` reason.
    pub fn run_snapshot_action(
        &mut self,
        action: crate::emulatorsnapshot::SnapshotAction,
    ) -> Result<crate::emulatorsnapshot::SnapshotResult, String> {
        let serial = self
            .selected_device
            .clone()
            .ok_or_else(|| "Select an emulator first.".to_string())?;
        let is_emulator = self.device_infos.iter().any(|info| {
            info.serial == serial && info.kind == crate::devices::DeviceKind::Emulator
        }) || serial.starts_with("emulator-");
        if !is_emulator {
            return Err(format!("{serial} is not an emulator."));
        }
        let name = self.snapshot_name.trim().to_string();
        if name.is_empty() {
            return Err("Enter a snapshot name.".to_string());
        }
        let command = crate::emulatorsnapshot::action_command(&serial, action, &name)?;
        let output = self.run_adb_command(&command)?;
        let result = crate::emulatorsnapshot::parse_result(action, &name, &output);
        self.banner = Some(if result.success {
            Banner::Info(result.message.clone())
        } else {
            Banner::Error(result.message.clone())
        });
        self.snapshot_result = Some(result.clone());
        Ok(result)
    }

    /// Parse the pasted GPX/KML route.
    pub fn load_location_route(&mut self) {
        let text = self.location_route_text.clone();
        let mut points = crate::locationroute::parse_gpx(&text);
        if points.is_empty() {
            points = crate::locationroute::parse_kml(&text);
        }
        if points.is_empty() {
            self.banner = Some(Banner::Error(
                "No track points found in the pasted route.".to_string(),
            ));
            return;
        }
        self.location_route_points = points;
        self.location_replay = None;
    }

    /// Start pacing the loaded route on the selected emulator.
    ///
    /// Fixes are scheduled by great-circle distance at `speed_mps` and never
    /// sent closer than 250 ms apart; the guest must report within 50 m of a
    /// fix before the next one is sent.
    pub fn start_location_replay(&mut self, speed_mps: f64) -> Result<(), String> {
        let serial = self
            .selected_device
            .clone()
            .ok_or_else(|| "Select an emulator first.".to_string())?;
        if self.location_route_points.is_empty() {
            return Err("Load a route first.".to_string());
        }
        self.location_replay = Some(crate::locationroute::Replay::new(
            &serial,
            &self.location_route_points,
            speed_mps,
            250,
            50.0,
        ));
        Ok(())
    }

    /// Advance the route replay one frame: send a due fix or check the pending
    /// one against the emulator's location.
    ///
    /// The `adb emu geo fix` command and the `dumpsys location` read both run
    /// hidden through [`Self::run_adb_command`]. The returned
    /// [`crate::locationroute::Step`] is what the dialog shows.
    pub fn step_location_replay(&mut self, elapsed_ms: u64) -> crate::locationroute::Step {
        let Some(mut replay) = self.location_replay.take() else {
            return crate::locationroute::Step::Failed {
                command: None,
                message: "No route replay is running.".to_string(),
            };
        };
        let serial = self.selected_device.clone().unwrap_or_default();
        let observe_command = format!("adb -s {serial} shell dumpsys location");
        let mut run = |command: &str| self.run_adb_command(command);
        let mut observe = || self.run_adb_command(&observe_command);
        let step = crate::locationroute::step(&mut replay, elapsed_ms, &mut run, &mut observe);
        self.location_replay = Some(replay);
        step
    }

    /// Cycle the selected foldable posture, keeping it only if the guest agrees.
    ///
    /// Sends the hinge command, then reads `adb shell wm size` and compares it
    /// with the posture through [`crate::foldableposture::guest_confirms`]. A
    /// non-hinged profile is refused before any command runs.
    pub fn next_posture(&mut self) {
        let profile = self.posture_profile();
        let Some(name) = crate::foldableposture::next_posture(&profile, &self.posture_name)
        else {
            self.banner = Some(Banner::Error(format!(
                "{profile} has no hinge; fold postures need a foldable profile."
            )));
            return;
        };
        let Some(posture) = crate::foldableposture::by_name(&name) else {
            return;
        };
        let Some(serial) = self.selected_device.clone() else {
            self.banner = Some(Banner::Error("Select an emulator first.".to_string()));
            return;
        };
        let command = crate::foldableposture::apply_command(&serial, &posture);
        let apply = command.lines().next().unwrap_or(&command).to_string();
        if let Err(message) = self.run_adb_command(&apply) {
            self.banner = Some(Banner::Error(message));
            return;
        }
        let size_command = format!("adb -s {serial} shell wm size");
        let output = match self.run_adb_command(&size_command) {
            Ok(output) => output,
            Err(message) => {
                self.banner = Some(Banner::Error(message));
                return;
            }
        };
        match crate::foldableposture::guest_confirms(&posture, &output) {
            Some(true) => {
                self.posture_name = posture.name.clone();
                self.banner = Some(Banner::Info(format!(
                    "{} (guest confirmed)",
                    crate::foldableposture::config_description(&posture)
                )));
            }
            Some(false) => {
                self.banner = Some(Banner::Error(format!(
                    "{} not shown: the guest reports a different screen size.",
                    posture.name
                )));
            }
            None => {
                self.banner = Some(Banner::Error(
                    "The guest did not report a screen size.".to_string(),
                ));
            }
        }
    }

    /// Profile used for the fold-posture check: the selected AVD, else the
    /// AVD named in the snapshots section.
    fn posture_profile(&self) -> String {
        self.selected_device
            .as_ref()
            .and_then(|serial| {
                self.device_infos
                    .iter()
                    .find(|info| &info.serial == serial)
            })
            .and_then(|info| info.avd.clone())
            .filter(|avd| !avd.is_empty())
            .unwrap_or_else(|| self.snapshot_avd.clone())
    }

    /// Parse the pasted sdkmanager system-image listing.
    pub fn load_system_images(&mut self) {
        // The pasted listing still feeds the existing display field.
        self.system_images = crate::imagefilter::parse_sdkmanager(&self.image_listing);
        let scanned = self
            .sdk_location
            .as_ref()
            .map(|sdk| crate::avd::system_images(&sdk.root))
            .unwrap_or_default();
        self.avd_wizard_images =
            crate::avd::filter_images(&scanned, &self.avd_wizard_api, &self.avd_wizard_abi)
                .into_iter()
                .cloned()
                .collect();
        self.avd_wizard_image = 0;
        if self.avd_wizard_images.is_empty() {
            self.banner = Some(Banner::Error(format!(
                "No system image matches API {:?} ABI {:?}.",
                self.avd_wizard_api.trim(),
                self.avd_wizard_abi.trim()
            )));
        } else {
            self.banner = Some(Banner::Info(format!(
                "{} system image(s) for API {:?} ABI {:?}.",
                self.avd_wizard_images.len(),
                self.avd_wizard_api.trim(),
                self.avd_wizard_abi.trim()
            )));
        }
    }

    /// Cycle the emulator orientation control.
    pub fn next_rotation(&mut self) {
        let rotation = match self.rotation_name.as_str() {
            "Portrait" => crate::devicerotate::Rotation::Landscape,
            "Landscape" => crate::devicerotate::Rotation::ReversePortrait,
            "ReversePortrait" => crate::devicerotate::Rotation::ReverseLandscape,
            _ => crate::devicerotate::Rotation::Portrait,
        };
        self.rotation_name = crate::devicerotate::label(rotation).to_string();
    }

    /// Open Move Class for the type at the caret (F6).
    pub fn open_move_class(&mut self) {
        self.move_class_type = self.word_at_caret().unwrap_or_default();
        self.move_class_target.clear();
        self.move_class_plan = None;
        self.move_class_open = true;
    }

    /// Compute the move plan for the dialog fields.
    pub fn preview_move_class(&mut self) {
        let type_name = self.move_class_type.trim().to_string();
        let target = self.move_class_target.trim().to_string();
        if type_name.is_empty() || target.is_empty() {
            self.banner = Some(Banner::Error(
                "Type and target package are required.".to_string(),
            ));
            return;
        }
        let files = self.project_source_files();
        let borrowed: Vec<(String, &str)> = files
            .iter()
            .map(|(path, text)| (path.clone(), text.as_str()))
            .collect();
        let declaring = crate::moveclass::declaring_files(&borrowed, &type_name);
        if declaring.len() > 1 {
            self.banner = Some(Banner::Error(format!(
                "{type_name} is declared in {} files; refusing an ambiguous move.",
                declaring.len()
            )));
            self.move_class_plan = None;
            return;
        }
        match crate::moveclass::plan(&borrowed, &type_name, &target) {
            Some(plan) => {
                self.banner = Some(Banner::Info(format!(
                    "{} -> {}: {} edit(s)",
                    plan.source,
                    plan.target,
                    plan.edits.len()
                )));
                self.move_class_plan = Some(plan);
            }
            None => {
                self.banner = Some(Banner::Error(format!(
                    "No declaration of {type_name} found."
                )));
                self.move_class_plan = None;
            }
        }
    }

    /// Apply the plan: package and import edits, then move the declaring file
    /// on disk when it is not open in a buffer.
    pub fn apply_move_class(&mut self) -> Result<(), String> {
        let Some(plan) = self.move_class_plan.clone() else {
            return Err("Preview the move first.".to_string());
        };
        if self.lsp.is_none() {
            // SEMLOCK (A3.001): the lexical planner matches a type by name;
            // without semantic resolution an open class must not be saved,
            // moved on disk and retargeted blindly.
            return Err(
                "Move Class needs a language server for reliable symbol resolution."
                    .to_string(),
            );
        }
        let target = plan.target.clone();
        let type_name = self.move_class_type.trim().to_string();
        let mut groups: Vec<(String, Vec<crate::moveclass::Edit>)> = Vec::new();
        for edit in &plan.edits {
            match groups.iter_mut().find(|(path, _)| path == &edit.path) {
                Some((_, edits)) => edits.push(edit.clone()),
                None => groups.push((edit.path.clone(), vec![edit.clone()])),
            }
        }
        let mut declaring_path: Option<String> = None;
        for (path, edits) in groups {
            let path_buf = PathBuf::from(&path);
            let text = match self.tabs.iter().find(|doc| doc.path == path_buf) {
                Some(doc) => doc.text.clone(),
                None => fs::read_to_string(&path_buf).map_err(|e| format!("{path}: {e}"))?,
            };
            let new_text = crate::moveclass::apply_edits(&text, &edits);
            if new_text == text {
                continue;
            }
            if let Some(doc) = self.tabs.iter_mut().find(|doc| doc.path == path_buf) {
                let old = doc.text.clone();
                let before = doc.caret_state();
                doc.text = new_text;
                let (caret, anchor) = (doc.caret, doc.anchor);
                doc.set_caret(caret, anchor);
                let after = doc.caret_state();
                doc.record_command(&old, before, after);
            } else {
                write_atomically(&path_buf, new_text.as_bytes())
                    .map_err(|e| format!("{path}: {e}"))?;
            }
            if edits
                .iter()
                .any(|edit| edit.before.trim_start().starts_with("package "))
            {
                declaring_path = Some(path);
            }
        }
        let declaring = declaring_path.clone();
        if let Some(path) = declaring_path {
            let target_path = crate::moveclass::moved_path(&path, &target);
            if target_path != path {
                let source = PathBuf::from(&path);
                let destination = PathBuf::from(&target_path);
                // An open declaring file must not silently skip the disk
                // move: persist its buffer first, move the file, then
                // retarget the tab to the new path.
                if let Some(doc) = self.tabs.iter_mut().find(|doc| doc.path == source) {
                    if doc.dirty() {
                        match doc.save() {
                            Ok(()) => {}
                            Err(SaveError::Conflict) => {
                                return Err(format!(
                                    "{} changed on disk; resolve the conflict first.",
                                    source.display()
                                ));
                            }
                            Err(SaveError::Io(e)) => {
                                return Err(format!("{}: {e}", source.display()));
                            }
                        }
                    }
                }
                if let Some(parent) = destination.parent() {
                    fs::create_dir_all(parent)
                        .map_err(|e| format!("{}: {e}", parent.display()))?;
                }
                fs::rename(&source, &destination)
                    .map_err(|e| format!("{}: {e}", source.display()))?;
                if let Some(doc) = self.tabs.iter_mut().find(|doc| doc.path == source) {
                    doc.path = destination.clone();
                }
                self.banner = Some(Banner::Info(format!(
                    "Moved {type_name} to {target} ({target_path})."
                )));
            }
        }
        // Callers in the old package referred to the type without an import;
        // after the move they need one. This is the same-package repair the
        // class move implies.
        let source_package = plan.source.clone();
        let mut imports_added = 0;
        for (path, text) in self.project_source_files() {
            if Some(&path) == declaring.as_ref() {
                continue;
            }
            let Some(package) = crate::moveclass::package_of(&path, &text) else {
                continue;
            };
            if package != source_package {
                continue;
            }
            if crate::renamesites::rename_in_text(&text, &type_name, &type_name).1 == 0 {
                continue;
            }
            if text.contains(&format!("import {target}.{type_name}")) {
                continue;
            }
            let mut lines: Vec<String> = text.lines().map(str::to_string).collect();
            let Some(package_index) = lines
                .iter()
                .position(|line| line.trim_start().starts_with("package "))
            else {
                continue;
            };
            lines.insert(package_index + 1, String::new());
            lines.insert(package_index + 2, format!("import {target}.{type_name}"));
            let mut new_text = lines.join("\n");
            if text.ends_with('\n') {
                new_text.push('\n');
            }
            let path_buf = PathBuf::from(&path);
            if let Some(doc) = self.tabs.iter_mut().find(|doc| doc.path == path_buf) {
                let old = doc.text.clone();
                let before = doc.caret_state();
                doc.text = new_text;
                let (caret, anchor) = (doc.caret, doc.anchor);
                doc.set_caret(caret, anchor);
                let after = doc.caret_state();
                doc.record_command(&old, before, after);
            } else {
                write_atomically(&path_buf, new_text.as_bytes())
                    .map_err(|e| format!("{path}: {e}"))?;
            }
            imports_added += 1;
        }
        if imports_added > 0 {
            self.banner = Some(Banner::Info(format!(
                "Added {imports_added} import(s) for {type_name} in the old package."
            )));
        }
        self.move_class_open = false;
        Ok(())
    }

    /// Open a Go to File hit, honouring a `:line[:column]` suffix in the query.
    pub fn open_goto_query(&mut self, path: &Path) {
        let query = crate::gotoquery::parse(&self.goto_file_query);
        self.goto_file_open = false;
        self.request_file(path);
        if let Some(line) = query.line {
            self.open_at_line(path, line);
            // RS-050: open_at_line only knows the line, so a `:line:column`
            // suffix would be lost. Apply the column too; reveal_offset
            // clamps it to the line end for a stale remembered position.
            if query.column.is_some() {
                if let Some(offset) = self
                    .doc()
                    .and_then(|doc| crate::gotoquery::reveal_offset(&doc.text, &query))
                {
                    let mut landed = None;
                    if let Some(doc) = self.doc_mut() {
                        doc.set_caret(offset, offset);
                        landed = Some(line_col_at(&doc.text, offset));
                    }
                    if let Some(cursor) = landed {
                        self.cursor = cursor;
                    }
                    self.restore_editor = Some((path.to_path_buf(), offset, offset));
                }
            }
        }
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
            // Offer the choice instead of refusing: the dialog decides.
            self.close_others_prompt = Some(keep);
            return Ok(());
        }
        self.close_tabs_except(keep);
        Ok(())
    }

    /// The tab index the Close Others prompt is keeping, if any.
    pub fn close_others_pending(&self) -> Option<usize> {
        self.close_others_prompt
    }

    /// Resolve the Close Others prompt: save every dirty sibling, discard
    /// them, or cancel. A save conflict keeps the prompt open.
    pub fn resolve_close_others(&mut self, save: bool) {
        let Some(keep) = self.close_others_prompt.take() else {
            return;
        };
        if keep >= self.tabs.len() {
            return;
        }
        if save {
            for index in 0..self.tabs.len() {
                if index == keep || !self.tabs[index].dirty() {
                    continue;
                }
                let path = self.tabs[index].path.clone();
                match self.tabs[index].save() {
                    Ok(()) => {}
                    Err(SaveError::Conflict) => {
                        // Keep the prompt so the user can resolve the file.
                        self.close_others_prompt = Some(keep);
                        self.raise_save_conflict(&path);
                        return;
                    }
                    Err(SaveError::Io(e)) => {
                        self.banner = Some(Banner::Error(format!(
                            "Save failed for {}: {e}",
                            display_name(&path)
                        )));
                        self.close_others_prompt = Some(keep);
                        return;
                    }
                }
            }
        }
        self.close_tabs_except(keep);
    }

    fn close_tabs_except(&mut self, keep: usize) {
        let keep_path = self.tabs[keep].path.clone();
        self.tabs.retain(|doc| doc.path == keep_path);
        self.active_tab = 0;
        self.remember_tabs();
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

    /// `Ctrl+/`: comment or uncomment the caret's line.
    /// Comment or uncomment every line of a multi-line selection as one undo
    /// step. Returns false for single-line selections so the caret-line path
    /// (with its cursor adjustment) keeps handling them.
    fn toggle_comment_lines(&mut self) -> bool {
        let Some(before) = self.doc().map(Document::caret_state) else {
            return false;
        };
        let old_text = self.doc().map(|d| d.text.clone()).unwrap_or_default();
        let Some(doc) = self.doc_mut() else {
            return false;
        };
        let first = doc.caret.min(doc.anchor);
        let last = doc.caret.max(doc.anchor);
        let (start_line, _) = line_col_at(&doc.text, first);
        let (mut end_line, end_col) = line_col_at(&doc.text, last);
        if end_col == 1 && end_line > start_line {
            end_line -= 1;
        }
        if end_line == start_line {
            return false;
        }
        let is_xml = doc.extension() == "xml";
        // Commenting is decided for the whole block: if every line is already
        // commented the action uncomments, otherwise it comments all of them.
        let mut spans = Vec::new();
        for line in start_line..=end_line {
            let Some((start, _, content_end)) = line_span(&doc.text, line) else {
                continue;
            };
            let original = doc.text[start..content_end].to_string();
            let indent = original.len() - original.trim_start().len();
            let body = &original[indent..];
            let commented = if is_xml {
                body.starts_with("<!--") && body.ends_with("-->") && body.len() >= 7
            } else {
                body.starts_with("//")
            };
            spans.push((start, content_end, original, indent, commented));
        }
        if spans.is_empty() {
            return true;
        }
        let all_commented = spans.iter().all(|span| span.4);
        let mut edits: Vec<(usize, usize, String)> = Vec::new();
        for (start, content_end, original, indent, _) in spans {
            let body = &original[indent..];
            let replacement = if all_commented && is_xml {
                let inner = &body[4..body.len() - 3];
                let inner = inner.strip_prefix(' ').unwrap_or(inner);
                let inner = inner.strip_suffix(' ').unwrap_or(inner);
                format!("{}{}", &original[..indent], inner)
            } else if all_commented {
                let rest = body.strip_prefix("//").unwrap_or(body);
                let rest = rest.strip_prefix(' ').unwrap_or(rest);
                format!("{}{}", &original[..indent], rest)
            } else if is_xml {
                format!("{}<!-- {} -->", &original[..indent], body)
            } else {
                format!("{}// {}", &original[..indent], body)
            };
            edits.push((start, content_end, replacement));
        }
        // Apply from the end so the earlier offsets stay valid.
        for (start, end, replacement) in edits.iter().rev() {
            doc.text.replace_range(*start..*end, replacement);
        }
        // Selection preserved in line terms: from the first line's start to
        // the last touched line's end.
        let anchor = offset_of(&doc.text, start_line, 1);
        let end_line_len = doc
            .text
            .lines()
            .nth(end_line.saturating_sub(1))
            .map(|line| line.chars().count())
            .unwrap_or(0);
        let caret = offset_of(&doc.text, end_line, end_line_len + 1);
        doc.set_caret(caret, anchor);
        let after = doc.caret_state();
        doc.record_command(&old_text, before, after);
        self.cursor = line_col_at(&doc.text, caret);
        self.caret = None;
        self.goto = None;
        true
    }

    pub fn toggle_comment(&mut self) {
        if self.toggle_comment_lines() {
            return;
        }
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
                    Some(doc) if doc.extension() == "toml" => crate::tomlmini::parse(&doc.text)
                        .entries
                        .iter()
                        .map(|entry| crate::structure::Item {
                            label: if entry.section.is_empty() {
                                entry.key.clone()
                            } else {
                                format!("{}.{}", entry.section, entry.key)
                            },
                            kind: crate::structure::ItemKind::Field,
                            line: entry.line,
                            depth: 0,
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
                    Some(doc) if doc.extension() == "md" => crate::mdoutline::headings(&doc.text)
                        .into_iter()
                        .map(|heading| crate::structure::Item {
                            label: heading.text,
                            kind: crate::structure::ItemKind::Element,
                            line: heading.line,
                            depth: heading.level.saturating_sub(1),
                        })
                        .collect(),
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
        let label: String = crate::utf8boundary::ellipsize(
            doc.text
                .lines()
                .nth(line.saturating_sub(1))
                .unwrap_or("")
                .trim(),
            60,
        );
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

    /// Rescan the project for TODO-style comments.
    ///
    /// The walk is the project's own file list, not the display tree (which
    /// stops at [`MAX_TREE_ENTRIES`]), so markers in later files are not
    /// silently missing; the result is still capped so a huge tree cannot
    /// stall a frame.
    pub fn scan_todos(&mut self) {
        self.todos.clear();
        let Some(project) = self.project.clone() else {
            return;
        };
        let ignores = fs::read_to_string(project.join(".gitignore"))
            .map(|text| crate::ignore::parse(&text))
            .unwrap_or_else(|_| crate::ignore::parse(""));
        let mut visited = 0usize;
        walk_android_files(&project, &mut |path| {
            if self.todos.len() >= 500 || visited >= 200_000 {
                return;
            }
            visited += 1;
            let relative = path
                .strip_prefix(&project)
                .unwrap_or(path)
                .to_string_lossy()
                .replace('\\', "/");
            if crate::ignore::is_ignored(&ignores, &relative, false) {
                return;
            }
            let Ok(metadata) = fs::metadata(path) else {
                return;
            };
            if metadata.len() > 4 * 1024 * 1024 {
                return;
            }
            let Ok(text) = fs::read_to_string(path) else {
                return;
            };
            self.todos.extend(todo_items_in(path, &text));
        });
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
        let query = self.goto_line_query.trim().to_string();
        // `line:column` applies both coordinates; a bare number is line only.
        let (line, column) = match query.split_once(':') {
            Some((line, column)) => {
                let line: usize = line
                    .parse()
                    .map_err(|_| "Enter a line number.".to_string())?;
                let column: usize = column
                    .parse()
                    .map_err(|_| "Enter a column number.".to_string())?;
                (line, column)
            }
            None => (
                query
                    .parse()
                    .map_err(|_| "Enter a line number.".to_string())?,
                1,
            ),
        };
        let Some(path) = self.doc().map(|doc| doc.path.clone()) else {
            return Ok(());
        };
        let max = self
            .doc()
            .map(|doc| doc.text.lines().count().max(1))
            .unwrap_or(1);
        self.goto_line_open = false;
        self.open_at_line(&path, line.clamp(1, max));
        // Land on the exact column too, counted in chars so Unicode lines
        // address the same position the user sees.
        if let Some(doc) = self.tabs.iter_mut().find(|doc| doc.path == path) {
            let line = line.clamp(1, max);
            let line_start = offset_of(&doc.text, line, 1);
            let line_len = doc
                .text
                .lines()
                .nth(line - 1)
                .map(|text| text.chars().count())
                .unwrap_or(0);
            let column = column.max(1).min(line_len + 1);
            let offset = line_start + column - 1;
            doc.set_caret(offset, offset);
            self.cursor = (line, column);
            self.restore_editor = Some((path, offset, offset));
        }
        Ok(())
    }

    /// Send one Android key event to the selected device.
    pub fn device_key(&mut self, code: &str) -> Result<(), String> {
        let (adb, serial) = self.device_target()?;
        crate::adb::shell(&adb, &serial, &format!("input keyevent {code}"))?;
        Ok(())
    }

    /// Send a named Android key (e.g. "HOME") to the selected device.
    pub fn device_key_named(&mut self, name: &str) -> Result<(), String> {
        let code = crate::keycodes::code(name)
            .ok_or_else(|| format!("Unknown Android key {name}"))?;
        self.device_key(&code.to_string())
    }

    /// CODEOWNERS owners for a project-relative path.
    pub fn codeowners_for(&self, relative: &str) -> Vec<String> {
        crate::codeowners::owners_for(&self.codeowners, &relative.replace('\\', "/"))
            .into_iter()
            .map(str::to_string)
            .collect()
    }

    /// Capture a PNG screenshot of the selected device into the project's
    /// `screenshots/` folder and return its path.
    pub fn device_screenshot(&mut self) -> Result<PathBuf, String> {
        let (adb, serial) = self.device_target()?;
        let args = crate::capture::screencap_args(&serial);
        let mut command = Command::new(&adb);
        command.args(&args).stdin(Stdio::null());
        crate::processext::hide_window(&mut command);
        let output = command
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

    /// Interrupt the running terminal command (Ctrl+C), keeping the shell.
    pub fn interrupt_terminal(&mut self) -> Result<(), String> {
        let Some(terminal) = self.terminal.as_mut() else {
            return Err("terminal is not running".to_string());
        };
        terminal.interrupt()
    }

    /// End the terminal shell. It restarts on the next command.
    pub fn stop_terminal(&mut self) -> Result<(), String> {
        match self.terminal.take() {
            Some(mut terminal) => terminal.stop(),
            None => Ok(()),
        }
    }

    /// Convert the selection (or the whole document) in place as one undo step.
    pub fn convert_selection(
        &mut self,
        conversion: crate::textconvert::Conversion,
    ) -> Result<(), String> {
        let transform = |text: &str| crate::textconvert::convert(text, conversion);
        self.transform_selection(transform)
    }

    /// Canonicalise the selection as JSON (sorted keys, stable layout).
    pub fn canonical_json_selection(&mut self) -> Result<(), String> {
        self.transform_selection(|text| crate::jsoncanon::canonical(text))
    }

    /// Minify the selection as XML.
    pub fn minify_xml_selection(&mut self) -> Result<(), String> {
        self.transform_selection(|text| Ok(crate::xmlmin::minify(text)))
    }

    /// Reformat the selection as SQL.
    pub fn format_sql_selection(&mut self) -> Result<(), String> {
        self.transform_selection(|text| Ok(crate::sqlformat::format(text)))
    }

    /// Apply `transform` to the selection (or the whole document) as one undo
    /// step, moving the caret to the end of the replaced text.
    fn transform_selection(
        &mut self,
        transform: impl FnOnce(&str) -> Result<String, String>,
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
        let converted = transform(&selected)?;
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
    ///
    /// Starts linked editing: the first `$NAME$` slot is selected, Tab moves
    /// between slots and values typed into a slot update its mirrors.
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
        let (expanded, caret_in_body) = crate::livetemplates::expand_with_slots(body, &indent);
        let caret = doc.caret;
        let mut new: String = old.chars().take(caret).collect();
        new.push_str(&expanded);
        new.extend(old.chars().skip(caret));

        let before = doc.caret_state();
        doc.text = new.clone();
        let new_caret = caret + caret_in_body;
        doc.set_caret(new_caret, new_caret);
        let after = doc.caret_state();
        doc.record_command(&old, before, after);
        let path = doc.path.clone();
        self.templates_open = false;

        let session = crate::livetemplates::Session::start(&new, caret);
        if session.is_active() {
            if let Some(slot) = session.current() {
                // Select the whole marker so typing replaces it.
                self.restore_editor = Some((path, slot.end, slot.start));
            }
            self.live_template = Some(session);
        }
    }

    /// Handle Tab/Shift+Tab inside a live template session.
    ///
    /// Propagates the value typed into the active slot to its mirrors, then
    /// moves to the next or previous slot. Returns `false` when no session
    /// consumed the key.
    pub fn live_template_tab(&mut self, backward: bool) -> bool {
        let Some(mut session) = self.live_template.take() else {
            return false;
        };
        if !session.is_active() {
            return false;
        }
        let Some(doc) = self.doc_mut() else {
            return false;
        };
        let old = doc.text.clone();
        if old != session.text {
            if let Some(slot) = session.current() {
                if let Some(value) = crate::livetemplates::inserted_text(&session.text, &old) {
                    let applied = crate::livetemplates::apply_value(&old, &slot, &value);
                    if applied != old {
                        let before = doc.caret_state();
                        doc.text = applied;
                        let after = doc.caret_state();
                        doc.record_command(&old, before, after);
                    }
                }
            }
            session.text = doc.text.clone();
        }
        let moved = if backward {
            session.previous()
        } else {
            session.next()
        };
        if moved {
            let path = doc.path.clone();
            let (primary, secondary) = session
                .current()
                .map(|slot| (slot.end, slot.start))
                .unwrap_or((session.caret, session.caret));
            doc.set_caret(primary, secondary);
            self.restore_editor = Some((path, primary, secondary));
        }
        if session.is_active() {
            self.live_template = Some(session);
        }
        true
    }

    /// Leave linked editing without changing the text.
    pub fn finish_live_template(&mut self) {
        if let Some(mut session) = self.live_template.take() {
            session.finish();
        }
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
            LineOperation::TabsToSpaces => crate::spaces::tabs_to_spaces(&selected, 4),
            LineOperation::SpacesToTabs => crate::spaces::spaces_to_tabs(&selected, 4),
            LineOperation::Wrap => crate::wordwrap::wrap(&selected, 80),
            LineOperation::Unwrap => crate::wordwrap::unwrap(&selected),
            LineOperation::AlignAssignments => crate::tabsalign::align_assignments(&selected),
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
        // RS-432 acceptance: a mixed-case selection becomes uppercase; only
        // single-case text flips. The whole-document case keeps per-char.
        let has_upper = selected.chars().any(char::is_uppercase);
        let has_lower = selected.chars().any(char::is_lowercase);
        let changed = if start != end && has_upper && has_lower {
            selected.to_uppercase()
        } else {
            crate::caseconv::toggle_case(&selected)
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
    }

    /// Grow the selection to the next syntactic level (Ctrl+W).
    pub fn extend_selection(&mut self) {
        let Some(doc) = self.doc_mut() else {
            return;
        };
        let start = doc.caret.min(doc.anchor);
        let end = doc.caret.max(doc.anchor);
        let (new_start, new_end) = crate::selections::expand(&doc.text, start, end);
        doc.set_caret(new_end, new_start);
    }

    /// Shrink the selection one level (Ctrl+Shift+W).
    pub fn shrink_selection(&mut self) {
        let Some(doc) = self.doc_mut() else {
            return;
        };
        let start = doc.caret.min(doc.anchor);
        let end = doc.caret.max(doc.anchor);
        let (new_start, new_end) = crate::selections::shrink(&doc.text, start, end);
        doc.set_caret(new_end, new_start);
    }

    // --------------------------------------------------------- file actions

    pub fn open_new_file(&mut self) {
        self.new_file_open = true;
        self.new_file_query.clear();
        self.new_file_focus = true;
    }

    /// Open the New Module wizard (RS-005).
    pub fn open_new_module(&mut self) {
        self.new_module_open = true;
        self.new_module_error = None;
        if self.new_module_namespace.is_empty() {
            // Prefill from the project's applicationId when one is synced.
            self.new_module_namespace = self
                .configs
                .get(self.selected_config)
                .map(|config| config.application_id.clone())
                .unwrap_or_default();
        }
    }

    /// Create the module on disk and include it in settings.gradle(.kts).
    pub fn create_module(&mut self) -> Result<(), String> {
        let Some(project) = self.project.clone() else {
            return Err("Open a project first.".to_string());
        };
        let spec = crate::newmodule::ModuleSpec {
            name: self.new_module_name.trim().to_string(),
            namespace: self.new_module_namespace.trim().to_string(),
            min_sdk: self.new_module_min_sdk,
        };
        crate::newmodule::validate(&spec)?;
        let directory = project.join(crate::newmodule::module_dir(&spec.name));
        if directory.exists() {
            return Err(format!("{} already exists.", directory.display()));
        }
        for file in crate::newmodule::plan(&spec) {
            let path = directory.join(&file.relative_path);
            if let Some(parent) = path.parent() {
                fs::create_dir_all(parent)
                    .map_err(|e| format!("Could not create {}: {e}", parent.display()))?;
            }
            fs::write(&path, &file.content)
                .map_err(|e| format!("Could not write {}: {e}", path.display()))?;
        }
        for settings in ["settings.gradle.kts", "settings.gradle"] {
            let path = project.join(settings);
            if let Ok(text) = fs::read_to_string(&path) {
                let updated = crate::newmodule::add_include(&text, &spec.name);
                if updated != text {
                    fs::write(&path, updated)
                        .map_err(|e| format!("Could not update {settings}: {e}"))?;
                }
                break;
            }
        }
        self.new_module_open = false;
        self.tree = scan_tree(&project);
        Ok(())
    }

    /// Create the typed relative path inside the project and open it, with the
    /// starter content the file template gives that extension.
    pub fn create_new_file(&mut self) -> Result<(), String> {
        let Some(project) = self.project.clone() else {
            return Err("Open a project first.".to_string());
        };
        let relative = self.new_file_query.trim().to_string();
        let future = crate::fileops::validate_new_path(&project, &relative)?;
        // Android resources have strict folder and file name rules; catch a
        // bad name before anything is written.
        if let Some(resource) = crate::resname::parse_path(&relative.replace('\\', "/")) {
            if let Some(folder) = future
                .parent()
                .and_then(|parent| parent.file_name())
                .map(|name| name.to_string_lossy().to_string())
            {
                crate::resname::validate_folder(&folder)?;
            }
            crate::resname::validate_name(&resource.name)?;
        }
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
        crate::fileops::delete_file(&project, &path)?;
        self.delete_file_open = false;
        self.tabs.retain(|doc| doc.path != path);
        if self.active_tab >= self.tabs.len() {
            self.active_tab = self.tabs.len().saturating_sub(1);
        }
        self.tree = scan_tree(&project);
        Ok(())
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
            self.symbol_index_invalidated = false;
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
        for node in tree.iter().filter(|node| !node.is_dir).take(200_000) {
            if self.symbol_index.len() >= 5000 {
                break;
            }
            let Ok(metadata) = fs::metadata(&node.path) else {
                continue;
            };
            if metadata.len() > 4 * 1024 * 1024 {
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
    ///
    /// A built index that goes stale is marked invalidated; a never-built one
    /// stays distinguishable from it.
    pub fn invalidate_symbol_index(&mut self) {
        if self.symbol_index_scanned {
            self.symbol_index_invalidated = true;
        }
        self.symbol_index_scanned = false;
    }

    /// Readiness of the symbol index for the status bar.
    ///
    /// The label is `ready`, `stale` (built before an edit) or `empty` (never
    /// built), so the GUI can tell an invalidated index from a missing one.
    pub fn index_readiness(&self) -> (&'static str, String) {
        if self.symbol_index_scanned {
            return ("ready", format!("{} symbol(s)", self.symbol_index.len()));
        }
        if self.symbol_index_invalidated {
            (
                "stale",
                "index invalidated by a change; rescan needed".to_string(),
            )
        } else {
            ("empty", "no symbol index built".to_string())
        }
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

    /// Fill the history entries from `git log --decorate --name-status` text.
    pub fn load_git_history(&mut self, text: &str) {
        self.git_history_entries = parse_git_history(text);
    }

    /// Run `git log --decorate --name-status` hidden and load the entries.
    pub fn refresh_git_history(&mut self) -> Result<(), String> {
        let Some(project) = self.project.clone() else {
            return Err("Open a project first.".to_string());
        };
        let mut command = Command::new("git");
        command.args(["log", "--decorate", "--name-status"]);
        crate::processext::hide_window(&mut command);
        let output = command
            .current_dir(&project)
            .output()
            .map_err(|e| format!("could not run git: {e}"))?;
        if !output.status.success() {
            return Err(format!(
                "git log failed: {}",
                String::from_utf8_lossy(&output.stderr).trim()
            ));
        }
        self.load_git_history(&String::from_utf8_lossy(&output.stdout));
        Ok(())
    }

    // -------------------------------------------------- workspace time travel

    /// Texts of the workspace: open tabs plus files the checkpoints know.
    fn checkpoint_texts(&self) -> BTreeMap<String, String> {
        let mut texts: BTreeMap<String, String> = self
            .tabs
            .iter()
            .map(|doc| (doc.path.display().to_string(), doc.text.clone()))
            .collect();
        for snapshot in self.checkpoint_store.list() {
            for path in snapshot.files.keys().chain(snapshot.deleted.iter()) {
                if texts.contains_key(path) {
                    continue;
                }
                if let Ok(text) = fs::read_to_string(path) {
                    texts.insert(path.clone(), text);
                }
            }
        }
        texts
    }

    /// Record every open tab text as a checkpoint and return its id.
    ///
    /// Files the previous checkpoint knew are included while they still exist
    /// on disk, so the store only marks genuinely deleted files.
    pub fn save_checkpoint(&mut self, label: &str) -> u64 {
        let mut files: BTreeMap<String, String> = self
            .tabs
            .iter()
            .map(|doc| (doc.path.display().to_string(), doc.text.clone()))
            .collect();
        let known: Vec<String> = self
            .checkpoint_store
            .list()
            .last()
            .map(|snapshot| snapshot.files.keys().cloned().collect())
            .unwrap_or_default();
        for path in known {
            if files.contains_key(&path) {
                continue;
            }
            if let Ok(text) = fs::read_to_string(&path) {
                files.insert(path, text);
            }
        }
        let id = self.checkpoint_store.record(&files, label);
        self.banner = Some(Banner::Info(format!("Checkpoint {id} recorded: {label}")));
        id
    }

    /// Fill the preview of what restoring `id` would change.
    pub fn preview_checkpoint(&mut self, id: u64) {
        let current = self.checkpoint_texts();
        self.checkpoint_preview = self.checkpoint_store.preview(id, &current);
        let conflicts = self
            .checkpoint_preview
            .iter()
            .filter(|entry| entry.conflict)
            .count();
        self.banner = Some(Banner::Info(format!(
            "Checkpoint {id}: {} change(s), {conflicts} conflict(s).",
            self.checkpoint_preview.len()
        )));
    }

    /// Restore only `selected` paths of checkpoint `id`.
    ///
    /// Conflicting paths are refused unless `force` is set. Changed files go
    /// through [`Self::write_source_text`], so an open buffer is one undo step
    /// and a closed file is written atomically.
    pub fn restore_checkpoint(
        &mut self,
        id: u64,
        selected: &[String],
        force: bool,
    ) -> Result<(), String> {
        let current = self.checkpoint_texts();
        let restored = match self.checkpoint_store.restore(id, &current, selected, force) {
            Ok(restored) => restored,
            Err(error) => {
                self.banner = Some(Banner::Error(error.to_string()));
                return Err(error.to_string());
            }
        };
        for path in selected {
            match restored.get(path) {
                Some(text) => {
                    if current.get(path) != Some(text) {
                        self.write_source_text(Path::new(path), text)?;
                    }
                }
                None => {
                    if Path::new(path).exists() {
                        fs::remove_file(path).map_err(|e| format!("{path}: {e}"))?;
                    }
                    if let Some(index) =
                        self.tabs.iter().position(|doc| doc.path == Path::new(path))
                    {
                        self.close_tab_at(index);
                    }
                }
            }
        }
        self.banner = Some(Banner::Info(format!("Restored checkpoint {id}.")));
        Ok(())
    }

    /// Undo the last checkpoint restore.
    pub fn undo_checkpoint_restore(&mut self) -> Result<(), String> {
        let Some(texts) = self.checkpoint_store.undo() else {
            return Err("Nothing to undo.".to_string());
        };
        self.write_checkpoint_texts(&texts)?;
        self.banner = Some(Banner::Info("Checkpoint restore undone.".to_string()));
        Ok(())
    }

    /// Redo the restore last undone.
    pub fn redo_checkpoint_restore(&mut self) -> Result<(), String> {
        let Some(texts) = self.checkpoint_store.redo() else {
            return Err("Nothing to redo.".to_string());
        };
        self.write_checkpoint_texts(&texts)?;
        self.banner = Some(Banner::Info("Checkpoint restore redone.".to_string()));
        Ok(())
    }

    /// Write a whole checkpoint state through buffers or to disk.
    fn write_checkpoint_texts(
        &mut self,
        texts: &BTreeMap<String, String>,
    ) -> Result<(), String> {
        for (path, text) in texts {
            self.write_source_text(Path::new(path), text)?;
        }
        Ok(())
    }

    /// Restore one method of `path` from checkpoint `id` into the workspace.
    pub fn restore_checkpoint_method(
        &mut self,
        id: u64,
        path: &str,
        method: &str,
    ) -> Result<(), String> {
        let current = self.checkpoint_texts();
        let Some(merged) = self
            .checkpoint_store
            .restore_method(id, path, method, &current)
        else {
            return Err(format!("Could not find method {method} in {path}."));
        };
        self.write_source_text(Path::new(path), &merged)?;
        self.banner = Some(Banner::Info(format!("Restored {method} in {path}.")));
        Ok(())
    }

    // -------------------------------------------------------- performance modes

    /// Select a performance mode and refresh its derived settings.
    pub fn set_performance_mode(&mut self, mode: crate::perfmode::Mode) {
        self.performance_mode = mode;
        self.performance_settings = crate::perfmode::settings(mode);
        self.banner = Some(Banner::Info(crate::perfmode::summary(
            &self.performance_settings,
        )));
    }

    /// Advance Lite -> Balanced -> Performance -> Lite.
    pub fn cycle_performance_mode(&mut self) {
        self.set_performance_mode(self.performance_mode.next());
    }

    /// Whether `service` may start now given interactive work.
    ///
    /// A running build, a live debugger or unsaved documents block every
    /// background service in every mode; foreground services always pass.
    pub fn may_start_service(&self, service: crate::perfmode::Service) -> bool {
        let builds = usize::from(
            self.run
                .as_ref()
                .map(|run| run.is_running())
                .unwrap_or(false),
        );
        let debuggers = usize::from(matches!(
            self.debug.state,
            crate::debugger::SessionState::Attaching
                | crate::debugger::SessionState::WaitingForVm
                | crate::debugger::SessionState::Running
                | crate::debugger::SessionState::Paused
                | crate::debugger::SessionState::Suspended
                | crate::debugger::SessionState::Stopping
        ));
        let unsaved = self.tabs.iter().any(|doc| doc.dirty());
        crate::perfmode::may_start(
            self.performance_mode,
            builds,
            debuggers,
            unsaved,
            service,
        )
    }

    /// Whether the Kotlin language server may start now.
    ///
    /// This is the real background consumer of the performance mode.
    pub fn lsp_may_start(&self) -> bool {
        self.may_start_service(crate::perfmode::Service::LanguageServices)
    }

    /// Background services the current mode lets us pause.
    pub fn suspendable_services(&self) -> Vec<crate::perfmode::Service> {
        [
            crate::perfmode::Service::Indexing,
            crate::perfmode::Service::LanguageServices,
            crate::perfmode::Service::ProactiveAnalysis,
        ]
        .into_iter()
        .filter(|service| crate::perfmode::suspendable(self.performance_mode, *service))
        .collect()
    }

    /// Pause one background service, keeping it in the list with its state.
    pub fn suspend_service(
        &mut self,
        service: crate::perfmode::Service,
    ) -> Result<(), String> {
        if service.is_foreground() {
            return Err("Foreground services cannot be suspended.".to_string());
        }
        if !crate::perfmode::suspendable(self.performance_mode, service) {
            return Err(format!(
                "{service:?} is not suspendable in {} mode.",
                self.performance_mode.name()
            ));
        }
        if !self.suspended_services.contains(&service) {
            self.suspended_services.push(service);
        }
        Ok(())
    }

    /// Resume a suspended service; returns whether it was suspended.
    pub fn resume_service(&mut self, service: crate::perfmode::Service) -> bool {
        match self
            .suspended_services
            .iter()
            .position(|held| *held == service)
        {
            Some(index) => {
                self.suspended_services.remove(index);
                true
            }
            None => false,
        }
    }

    // ------------------------------------------------- portable workspaces

    /// User-visible settings as portable `key=value` entries.
    fn portable_settings(&self) -> Vec<crate::settingsexport::Setting> {
        let bindings = self
            .keymap
            .bindings
            .iter()
            .map(|binding| {
                format!(
                    "{}={}",
                    binding.action,
                    crate::keymap::format_chord(&binding.chord)
                )
            })
            .collect::<Vec<_>>()
            .join(";");
        let pairs: Vec<(&str, String)> = vec![
            ("editor.fontSize", self.editor_settings.font_size.to_string()),
            ("editor.tabSize", self.editor_settings.tab_size.to_string()),
            ("editor.softWrap", self.editor_settings.soft_wrap.to_string()),
            (
                "editor.formatOnSave",
                self.editor_settings.format_on_save.to_string(),
            ),
            (
                "editor.showLineNumbers",
                self.editor_settings.show_line_numbers.to_string(),
            ),
            (
                "editor.highlightCurrentLine",
                self.editor_settings.highlight_current_line.to_string(),
            ),
            ("keymap.name", self.keymap.name.clone()),
            ("keymap.bindings", bindings),
            ("theme.light", self.editor_light_theme.to_string()),
            ("preview.theme", self.preview_theme.clone()),
            (
                "performance.mode",
                self.performance_mode.name().to_string(),
            ),
            ("layout.projectWidth", self.project_width.to_string()),
            ("layout.buildHeight", self.build_height.to_string()),
            (
                "layout.structureHeight",
                self.structure_height.to_string(),
            ),
            ("search.excludes", self.excluded_folders.join(";")),
        ];
        pairs
            .into_iter()
            .map(|(key, value)| crate::settingsexport::Setting {
                key: key.to_string(),
                value,
                selected: true,
            })
            .collect()
    }

    /// Export the portable settings as JSON to `path`.
    ///
    /// Refuses to write when any entry is a machine-local path or a secret,
    /// naming the offending key instead of silently dropping it.
    pub fn export_portable_settings(&self, path: &Path) -> Result<(), String> {
        let settings = self.portable_settings();
        if let Some(private) = settings
            .iter()
            .find(|setting| crate::settingsexport::is_private(setting))
        {
            return Err(format!(
                "{} is machine-local or secret and cannot be exported.",
                private.key
            ));
        }
        let mut object = serde_json::Map::new();
        for line in crate::settingsexport::export_portable(&settings).lines() {
            if let Some((key, value)) = line.split_once('=') {
                object.insert(
                    key.to_string(),
                    serde_json::Value::String(value.to_string()),
                );
            }
        }
        let json = serde_json::to_string_pretty(&serde_json::Value::Object(object))
            .map_err(|error| error.to_string())?;
        if let Some(parent) = path.parent() {
            fs::create_dir_all(parent).map_err(|e| format!("{}: {e}", parent.display()))?;
        }
        write_atomically(path, json.as_bytes())
            .map_err(|e| format!("{}: {e}", path.display()))?;
        Ok(())
    }

    /// Import a portable settings JSON file, returning the applied keys.
    ///
    /// Every key must be a non-empty string entry; private paths and secrets
    /// are refused by name, and unknown keys leave the receiver's value.
    pub fn import_portable_settings(&mut self, path: &Path) -> Result<Vec<String>, String> {
        let text =
            fs::read_to_string(path).map_err(|e| format!("{}: {e}", path.display()))?;
        let value: serde_json::Value = serde_json::from_str(&text)
            .map_err(|e| format!("{}: {e}", path.display()))?;
        let object = value
            .as_object()
            .ok_or_else(|| "Expected a JSON object of settings.".to_string())?;
        let mut exported = String::new();
        for (key, value) in object {
            if key.trim().is_empty() {
                return Err("Empty setting key.".to_string());
            }
            let Some(value) = value.as_str() else {
                return Err(format!("{key} must be a string value."));
            };
            let setting = crate::settingsexport::Setting {
                key: key.clone(),
                value: value.to_string(),
                selected: true,
            };
            if crate::settingsexport::is_private(&setting) {
                return Err(format!(
                    "{key} is machine-local or secret; keeping the receiver value."
                ));
            }
            exported.push_str(key);
            exported.push('=');
            exported.push_str(value);
            exported.push('\n');
        }

        let current = self.portable_settings();
        let imported = crate::settingsexport::import(&current, &exported);
        let mut applied = Vec::new();
        for setting in imported {
            if self.apply_portable_setting(&setting.key, &setting.value)? {
                applied.push(setting.key);
            }
        }
        self.banner = Some(Banner::Info(format!(
            "Imported {} portable setting(s).",
            applied.len()
        )));
        Ok(applied)
    }

    /// Apply one portable key; `false` for keys this build does not know.
    fn apply_portable_setting(&mut self, key: &str, value: &str) -> Result<bool, String> {
        let boolean = || match value {
            "true" => Ok(true),
            "false" => Ok(false),
            other => Err(format!("{key} must be true or false, got {other:?}")),
        };
        match key {
            "editor.fontSize" => {
                self.editor_settings.font_size = value
                    .parse::<f32>()
                    .map_err(|_| format!("invalid {key}: {value}"))?
                    .clamp(8.0, 28.0);
            }
            "editor.tabSize" => {
                self.editor_settings.tab_size = value
                    .parse::<usize>()
                    .map_err(|_| format!("invalid {key}: {value}"))?
                    .clamp(1, 8);
            }
            "editor.softWrap" => self.editor_settings.soft_wrap = boolean()?,
            "editor.formatOnSave" => self.editor_settings.format_on_save = boolean()?,
            "editor.showLineNumbers" => self.editor_settings.show_line_numbers = boolean()?,
            "editor.highlightCurrentLine" => {
                self.editor_settings.highlight_current_line = boolean()?
            }
            "keymap.name" => self.keymap.name = value.to_string(),
            "keymap.bindings" => {
                let mut bindings = Vec::new();
                for entry in value.split(';').filter(|entry| !entry.is_empty()) {
                    let Some((action, chord)) = entry.split_once('=') else {
                        return Err(format!("invalid keymap binding {entry:?}"));
                    };
                    let chord = crate::keymap::parse_chord(chord)
                        .ok_or_else(|| format!("invalid chord {chord:?}"))?;
                    bindings.push(crate::keymap::Binding {
                        action: action.to_string(),
                        chord,
                    });
                }
                self.keymap.bindings = bindings;
            }
            "theme.light" => self.editor_light_theme = boolean()?,
            "preview.theme" => self.preview_theme = value.to_string(),
            "performance.mode" => {
                let mode = crate::perfmode::Mode::parse(value)
                    .ok_or_else(|| format!("unknown performance mode {value:?}"))?;
                self.set_performance_mode(mode);
            }
            "layout.projectWidth" => {
                self.project_width = value
                    .parse::<f32>()
                    .map_err(|_| format!("invalid {key}: {value}"))?;
            }
            "layout.buildHeight" => {
                self.build_height = value
                    .parse::<f32>()
                    .map_err(|_| format!("invalid {key}: {value}"))?;
            }
            "layout.structureHeight" => {
                self.structure_height = value
                    .parse::<f32>()
                    .map_err(|_| format!("invalid {key}: {value}"))?;
            }
            "search.excludes" => {
                self.excluded_folders = value
                    .split(';')
                    .map(str::trim)
                    .filter(|entry| !entry.is_empty())
                    .map(str::to_string)
                    .collect();
            }
            // Unknown keys keep the receiver's value.
            _ => return Ok(false),
        }
        Ok(true)
    }

    // ------------------------------------------------------------ extensions

    /// Install an extension from its small key/value manifest text.
    pub fn install_extension(&mut self, manifest_text: &str) -> Result<(), String> {
        let manifest = parse_extension_manifest(manifest_text)?;
        let id = manifest.id.clone();
        self.extension_host
            .install(manifest)
            .map_err(|error| error.to_string())?;
        self.extension_selected = self
            .extension_host
            .plugins
            .keys()
            .position(|known| known == &id)
            .unwrap_or(0);
        self.banner = Some(Banner::Info(format!("Installed extension {id}.")));
        Ok(())
    }

    /// Enable an installed extension.
    pub fn enable_extension(&mut self, id: &str) -> Result<(), String> {
        self.extension_host
            .enable(id)
            .map_err(|error| error.to_string())
    }

    /// Disable an extension (it must be stopped first).
    pub fn disable_extension(&mut self, id: &str) -> Result<(), String> {
        self.extension_host
            .disable(id)
            .map_err(|error| error.to_string())
    }

    /// Start an enabled extension once its permissions are granted.
    pub fn start_extension(&mut self, id: &str) -> Result<(), String> {
        self.extension_host
            .start(id)
            .map_err(|error| error.to_string())
    }

    /// Stop a running extension.
    pub fn stop_extension(&mut self, id: &str) -> Result<(), String> {
        self.extension_host
            .stop(id)
            .map_err(|error| error.to_string())
    }

    /// Grant one permission (label or identifier) to an installed extension.
    pub fn grant_extension_permission(
        &mut self,
        id: &str,
        permission: &str,
    ) -> Result<(), String> {
        if !self.extension_host.plugins.contains_key(id) {
            return Err(format!("unknown extension {id}"));
        }
        let permission = permission_from(permission)
            .ok_or_else(|| format!("unknown permission {permission}"))?;
        self.extension_host.grant(id, permission);
        Ok(())
    }

    /// Rows for the extension list: id and lifecycle label plus permissions.
    pub fn extension_rows(&self) -> Vec<(String, String)> {
        self.extension_host
            .plugins
            .iter()
            .map(|(id, plugin)| {
                let grants = self
                    .extension_host
                    .grants
                    .get(id)
                    .map(|grants| {
                        grants
                            .iter()
                            .map(|permission| permission.label())
                            .collect::<Vec<_>>()
                            .join(", ")
                    })
                    .unwrap_or_default();
                (id.clone(), format!("{} - {grants}", plugin.state.label()))
            })
            .collect()
    }

    /// Contain a crash in one extension; the others keep running.
    pub fn extension_crashed(&mut self, id: &str, message: &str) -> Result<(), String> {
        let Some(plugin) = self.extension_host.plugins.get_mut(id) else {
            return Err(format!("unknown extension {id}"));
        };
        plugin.crash(message);
        self.banner = Some(Banner::Error(format!(
            "Extension {id} crashed: {message}"
        )));
        Ok(())
    }

    /// Show `git diff` for one file in the diff viewer.
    pub fn open_git_diff(&mut self, relative: &str) -> Result<(), String> {
        let Some(project) = self.project.clone() else {
            return Err("Open a project first.".to_string());
        };
        let mut command = Command::new("git");
        command.arg("diff").arg("--").arg(relative);
        #[cfg(windows)]
        {
            use std::os::windows::process::CommandExt;
            command.creation_flags(0x0800_0000); // CREATE_NO_WINDOW
        }
        let output = command
            .current_dir(&project)
            .output()
            .map_err(|e| format!("could not run git: {e}"))?;
        let text = String::from_utf8_lossy(&output.stdout).to_string();
        let files = crate::patchparser::parse(&text);
        let mut lines = Vec::new();
        for file in &files {
            for hunk in &file.hunks {
                for line in &hunk.lines {
                    let (kind, text) = match line {
                        crate::patchparser::PatchLine::Context(text) => {
                            (crate::diff::DiffKind::Equal, text)
                        }
                        crate::patchparser::PatchLine::Add(text) => {
                            (crate::diff::DiffKind::Insert, text)
                        }
                        crate::patchparser::PatchLine::Remove(text) => {
                            (crate::diff::DiffKind::Delete, text)
                        }
                    };
                    lines.push(crate::diff::DiffLine {
                        kind,
                        text: text.clone(),
                        left_line: None,
                        right_line: None,
                    });
                }
            }
        }
        if lines.is_empty() {
            return Err(format!("No changes to diff for {relative}"));
        }
        self.diff_view = Some(DiffView {
            title: format!("git diff - {relative}"),
            lines,
        });
        Ok(())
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

    /// Forward one pointer event from the embedded mirror to the selected
    /// serial.
    ///
    /// `position` is in painted-view pixels and is mapped through
    /// [`crate::mirror::map_pointer`] with the stored view/device rects.
    /// Down/Move send motion events; Up sends one tap or swipe for the drag.
    /// Nothing is sent to a device that is not selected.
    pub fn forward_mirror_input(
        &mut self,
        position: (f32, f32),
        phase: MirrorPointerPhase,
    ) -> Result<(), String> {
        let command = self
            .mirror_command(position, phase)
            .ok_or_else(|| "No mirror geometry or serial to forward to.".to_string())?;
        self.run_mirror_command(&command)
    }

    /// adb command for one mirror pointer event, without running it.
    pub fn mirror_command(
        &mut self,
        position: (f32, f32),
        phase: MirrorPointerPhase,
    ) -> Option<String> {
        let serial = self.selected_device.clone()?;
        let (x, y) =
            crate::mirror::map_pointer(position, self.mirror_view, self.mirror_device)?;
        match phase {
            MirrorPointerPhase::Down => {
                self.mirror_drag_from = Some((x, y));
                self.mirror_drag_started = Some(std::time::Instant::now());
                crate::mirror::input_command(&serial, crate::mirror::MirrorInput::Down { x, y })
            }
            MirrorPointerPhase::Move => {
                crate::mirror::input_command(&serial, crate::mirror::MirrorInput::Move { x, y })
            }
            MirrorPointerPhase::Up => {
                let from = self.mirror_drag_from.take().unwrap_or((x, y));
                let duration = self
                    .mirror_drag_started
                    .take()
                    .map(|started| started.elapsed().as_millis() as u32)
                    .unwrap_or(0);
                crate::mirror::gesture_command(&serial, from, (x, y), duration)
            }
        }
    }

    /// Run one `adb -s <selected serial> ...` input command hidden.
    fn run_mirror_command(&mut self, command: &str) -> Result<(), String> {
        self.run_adb_command(command).map(|_| ())
    }

    /// Run one `adb ...` command hidden and return its combined output.
    fn run_adb_command(&self, command: &str) -> Result<String, String> {
        let adb = self
            .sdk_location
            .as_ref()
            .and_then(|sdk| sdk.adb.clone())
            .unwrap_or_else(|| PathBuf::from("adb"));
        let args = command.strip_prefix("adb ").unwrap_or(command);
        let mut process = if cfg!(windows)
            && matches!(
                adb.extension().and_then(|extension| extension.to_str()),
                Some("bat" | "cmd")
            )
        {
            let mut process = Command::new("cmd.exe");
            process.arg("/C").arg(&adb);
            process
        } else {
            Command::new(&adb)
        };
        process
            .args(args.split_whitespace())
            .stdin(Stdio::null())
            .stdout(Stdio::piped())
            .stderr(Stdio::piped());
        crate::processext::hide_window(&mut process);
        let output = process
            .output()
            .map_err(|error| format!("Could not run adb: {error}"))?;
        let mut text = String::from_utf8_lossy(&output.stdout).to_string();
        text.push_str(&String::from_utf8_lossy(&output.stderr));
        if !output.status.success() {
            return Err(format!("adb failed: {}", text.trim()));
        }
        Ok(text)
    }

    /// Discover wireless debugging services through adb mDNS and prefill the
    /// pairing dialog when a pairing service is found.
    pub fn discover_wireless(&mut self) -> Result<(), String> {
        let adb = self.wireless_adb()?;
        let mut command = Command::new(&adb);
        command.args(["mdns", "services"]).stdin(Stdio::null());
        crate::processext::hide_window(&mut command);
        let output = command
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

    /// Rebind the edited action to the edited chord.
    ///
    /// Returns `false` when the chord is invalid or no action is selected;
    /// the bindings are then unchanged. A rebind that collides with another
    /// action is accepted and surfaced by [`Self::keymap_conflicts`], exactly
    /// like Android Studio lets the user see and fix the collision.
    pub fn keymap_rebind(&mut self) -> bool {
        if self.keymap_edit_action.is_empty()
            || crate::keymap::parse_chord(&self.keymap_edit_chord).is_none()
        {
            return false;
        }
        self.keymap.bindings = crate::keymap::set(
            &self.keymap.bindings,
            &self.keymap_edit_action,
            &self.keymap_edit_chord,
        );
        true
    }

    /// Restore one action's built-in chord.
    pub fn keymap_reset(&mut self, action: &str) {
        self.keymap.bindings = crate::keymap::reset(&self.keymap.bindings, action);
    }

    /// Replace every binding with the built-in keymap.
    pub fn keymap_reset_all(&mut self) {
        self.keymap = crate::keymap::default_keymap();
    }

    /// Chords bound to more than one action in the active keymap.
    pub fn keymap_conflicts(&self) -> Vec<(String, Vec<String>)> {
        crate::keymap::conflicts(&self.keymap.bindings)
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

    /// Remove safely unused imports from the active file (Ctrl+Alt+O).
    ///
    /// Ambiguous names, aliases and imports referenced from string templates
    /// stay; the whole cleanup is one undo step.
    pub fn optimize_imports_active(&mut self) {
        let Some(doc) = self.doc_mut() else {
            return;
        };
        let extension = doc.extension();
        let old = doc.text.clone();
        let safe = crate::imports::safe_unused_imports(&old, &extension);
        if safe.is_empty() {
            self.banner = Some(Banner::Info("No unused imports to remove.".to_string()));
            return;
        }
        let lines: Vec<usize> = safe.iter().map(|import| import.line).collect();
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
        let removed = lines.len();
        self.banner = Some(Banner::Info(format!(
            "Removed {removed} unused import{}.",
            if removed == 1 { "" } else { "s" }
        )));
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
        if self.gradle_offline {
            command.arg("--offline");
        }
        self.gradle_tasks_rx = Some(spawn_output(project, command, |text| {
            Ok(crate::gradletasks::parse_tasks(&text))
        }));
        self.gradle_tasks_open = true;
        self.gradle_tasks_query.clear();
    }

    /// Run any Gradle task chosen in the Gradle tool window.
    ///
    /// Generic tasks (test, lint, bundle, clean, custom) go through the
    /// wrapper directly: the assemble-only deployment path would reject them
    /// and could install an APK afterwards, which a lint run must never do.
    pub fn run_gradle_task(&mut self, name: &str) -> Result<(), String> {
        self.run_gradle_task_args(name, &[])
    }

    /// Run one test class or method of the active module and variant (RS-221).
    ///
    /// The Gradle task is derived from the synced variant, never guessed from
    /// the selected app, and the `--tests` pattern travels as one argument so
    /// the wrapper sees the exact test identity.
    pub fn run_test(&mut self, class: &str, method: Option<&str>) -> Result<(), String> {
        let class = class.trim();
        if class.is_empty() {
            return Err("Choose a test class.".to_string());
        }
        let module = self
            .configs
            .get(self.selected_config)
            .map(|config| config.module.clone())
            .unwrap_or_default();
        let Some(variant) = self.active_variant().map(|variant| variant.name.clone()) else {
            return Err("Sync the project first.".to_string());
        };
        let task = crate::testrunner::unit_test_task(&module, &variant);
        let filter = crate::testrunner::TestFilter {
            class: class.to_string(),
            method: method.map(str::to_string),
        };
        let args = crate::testrunner::test_filter_args(&filter);
        let extra: Vec<&str> = args.iter().map(String::as_str).collect();
        self.run_gradle_task_args(&task, &extra)
    }

    /// Run one local JVM test source file with a `--tests` filter.
    ///
    /// The module and variant come from the project layout and the synced
    /// model; the class comes from the file's package declaration (or its
    /// source folders). Execution goes through the existing hidden Gradle task
    /// runner, so nothing is installed or launched on a device.
    pub fn run_test_file(&mut self, path: &str) -> Result<(), String> {
        let (task, args) = self.test_file_invocation(path)?;
        let extra: Vec<&str> = args.iter().map(String::as_str).collect();
        self.run_gradle_task_args(&task, &extra)
    }

    /// Task and `--tests` arguments for one test source file.
    pub fn test_file_invocation(&self, path: &str) -> Result<(String, Vec<String>), String> {
        let normalized = path.replace('\\', "/");
        let file_name = normalized.rsplit('/').next().unwrap_or("");
        let stem = file_name
            .rsplit_once('.')
            .map(|(stem, _)| stem)
            .unwrap_or(file_name);
        let is_test = stem.ends_with("Test")
            || stem.ends_with("Tests")
            || normalized.contains("/src/test/")
            || normalized.contains("/src/androidTest/");
        if !is_test {
            return Err(format!("{path} is not a test source file."));
        }
        if normalized.contains("/src/androidTest/") {
            return Err(
                "Instrumented tests need a device; this runner runs local JVM tests.".to_string(),
            );
        }
        let Some(variant) = self.active_variant().map(|variant| variant.name.clone()) else {
            return Err("Sync the project first.".to_string());
        };
        let module = self.module_for_path(&normalized);
        let class = self.test_class_name(&normalized, stem);
        let task = crate::testrunner::unit_test_task(&module, &variant);
        let args = crate::testrunner::test_filter_args(&crate::testrunner::TestFilter {
            class,
            method: None,
        });
        Ok((task, args))
    }

    /// Gradle module path for a project file (`app/src/...` -> `:app`).
    fn module_for_path(&self, normalized: &str) -> String {
        let relative = self
            .project
            .as_ref()
            .and_then(|project| {
                let root = project
                    .display()
                    .to_string()
                    .replace('\\', "/")
                    .trim_end_matches('/')
                    .to_string();
                normalized
                    .strip_prefix(&root)
                    .map(|rest| rest.trim_start_matches('/').to_string())
            })
            .unwrap_or_else(|| normalized.to_string());
        relative
            .split('/')
            .next()
            .filter(|first| !first.is_empty() && *first != "src")
            .map(|first| format!(":{first}"))
            .unwrap_or_default()
    }

    /// Fully qualified class from the package line or the source folders.
    fn test_class_name(&self, normalized: &str, stem: &str) -> String {
        let text = self
            .tabs
            .iter()
            .find(|doc| doc.path.display().to_string().replace('\\', "/") == normalized)
            .map(|doc| doc.text.clone())
            .or_else(|| fs::read_to_string(normalized).ok())
            .unwrap_or_default();
        if let Some(package) = text.lines().find_map(|line| {
            line.trim()
                .strip_prefix("package ")
                .map(|rest| rest.trim_end_matches(';').trim())
        }) {
            return format!("{package}.{stem}");
        }
        if let Some(index) = normalized
            .find("/java/")
            .or_else(|| normalized.find("/kotlin/"))
        {
            let after = &normalized[index + 6..];
            let mut parts: Vec<&str> = after.split('/').collect();
            parts.pop();
            parts.push(stem);
            return parts.join(".");
        }
        stem.to_string()
    }

    /// Run any Gradle task with extra flags through the wrapper. This is the
    /// generic execution path: it never installs or launches anything.
    pub fn run_gradle_task_args(&mut self, name: &str, extra: &[&str]) -> Result<(), String> {
        self.gradle_tasks_open = false;
        let task = name.trim().to_string();
        if task.is_empty() {
            return Err("Choose a Gradle task.".to_string());
        }
        if self.is_running() {
            return Err("A run is already in progress.".to_string());
        }
        let Some(project) = self.project.clone() else {
            return Err("Open a project first.".to_string());
        };
        let wrapper = if cfg!(windows) {
            project.join("gradlew.bat")
        } else {
            project.join("gradlew")
        };
        if !wrapper.is_file() {
            return Err("No Gradle wrapper in this project.".to_string());
        }
        let mut command = if cfg!(windows) {
            let mut command = Command::new("cmd.exe");
            command.arg("/C").arg(&wrapper);
            command
        } else {
            Command::new(&wrapper)
        };
        command.arg("--console=plain").arg(&task);
        command.args(extra);
        if self.gradle_offline {
            command.arg("--offline");
        }
        // Spawn directly (not through spawn_output) so the child stays
        // killable: Cancel must verify the Gradle process actually stopped.
        // Still hidden: the IDE must never flash a console window.
        crate::processext::hide_window(&mut command);
        let mut child = command
            .current_dir(&project)
            .stdin(Stdio::null())
            .stdout(Stdio::piped())
            .stderr(Stdio::piped())
            .spawn()
            .map_err(|e| format!("Could not start Gradle: {e}"))?;
        self.gradle_run_pid = Some(child.id());
        let stdout = child.stdout.take();
        let stderr = child.stderr.take();
        let (tx, rx) = channel();
        let task_for_thread = task.clone();
        thread::spawn(move || {
            let mut text = String::new();
            if let Some(out) = stdout {
                for line in crate::lines::lossy_lines(BufReader::new(out)) {
                    if let Ok(line) = line {
                        text.push_str(&line);
                        text.push('\n');
                    }
                }
            }
            if let Some(err) = stderr {
                for line in crate::lines::lossy_lines(BufReader::new(err)) {
                    if let Ok(line) = line {
                        text.push_str(&line);
                        text.push('\n');
                    }
                }
            }
            let message = match child.wait() {
                Ok(status) if status.success() => Ok(format!("{task_for_thread}: BUILD SUCCESSFUL")),
                Ok(status) => {
                    let lines: Vec<&str> = text.lines().collect();
                    let tail: Vec<&str> = lines.iter().rev().take(8).rev().copied().collect();
                    Err(format!(
                        "{task_for_thread}: exit {} \n{}",
                        status.code().unwrap_or(-1),
                        tail.join("\n")
                    ))
                }
                Err(e) => Err(format!("{task_for_thread}: {e}")),
            };
            let _ = tx.send((message, text));
        });
        self.gradle_run_output.clear();
        self.gradle_run_rx = Some(rx);
        self.banner = Some(Banner::Info(format!("Running {task}…")));
        Ok(())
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

    /// Load the branch list in the background.
    pub fn refresh_branches(&mut self) {
        if self.branch_rx.is_some() {
            return;
        }
        let Some(project) = self.project.clone() else {
            return;
        };
        let mut command = Command::new("git");
        command.arg("branch").arg("-a");
        self.branch_rx = Some(spawn_output(project, command, |text| {
            Ok(crate::branchlist::parse(&text))
        }));
    }

    /// Load the recent commit log in the background.
    pub fn refresh_log(&mut self) {
        if self.log_rx.is_some() {
            return;
        }
        let Some(project) = self.project.clone() else {
            return;
        };
        let mut command = Command::new("git");
        command.args(["log", "-20", "--pretty=format:%H|%h|%an|%ad|%s"]);
        self.log_rx = Some(spawn_output(project, command, |text| {
            Ok(crate::gitlog::parse_pipe(&text))
        }));
    }

    /// Open the revision history of the active file (RS-316).
    pub fn open_file_history(&mut self) {
        let Some(project) = self.project.clone() else {
            return;
        };
        let Some(path) = self.doc().map(|doc| doc.path.clone()) else {
            return;
        };
        let relative = path
            .strip_prefix(&project)
            .map(|p| p.display().to_string())
            .unwrap_or_else(|_| path.display().to_string())
            .replace('\\', "/");
        let mut command = Command::new("git");
        command.args([
            "log",
            "--follow",
            "--pretty=format:%H|%h|%an|%ad|%s",
            "--",
            &relative,
        ]);
        self.file_history_title = relative;
        self.file_history_commits.clear();
        self.file_history_rx = Some(spawn_output(project, command, |text| {
            Ok(crate::gitlog::parse_pipe(&text))
        }));
        self.file_history_open = true;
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

    /// Load JUnit XML reports from a Gradle test-results tree. Reports older
    /// than the build start are ignored, so a stale file can never turn a
    /// failed build green. A `build_started` of 0 auto-detects the newest
    /// report cluster instead.
    ///
    /// The current results are only replaced when fresh reports are found: a
    /// failed or stale load keeps what the panel already shows.
    pub fn load_test_results(
        &mut self,
        directory: &Path,
        build_started: u64,
    ) -> Result<(), String> {
        self.test_results_error = None;
        if !directory.is_dir() {
            let message = format!("No test reports at {}", directory.display());
            self.test_results_error = Some(message.clone());
            return Err(message);
        }
        let mut reports = Vec::new();
        collect_xml_reports(directory, 0, &mut reports);
        let build_started = if build_started == 0 {
            let newest = reports
                .iter()
                .filter_map(|path| {
                    let modified = fs::metadata(path).ok()?.modified().ok()?;
                    modified
                        .duration_since(std::time::UNIX_EPOCH)
                        .ok()
                        .map(|duration| duration.as_secs())
                })
                .max()
                .unwrap_or(0);
            // Reports from one run are written within seconds of each other.
            newest.saturating_sub(5)
        } else {
            build_started
        };
        let mut suites = Vec::new();
        for path in reports {
            if !crate::testreport::is_fresh(&path, build_started) {
                continue;
            }
            if let Ok(text) = fs::read_to_string(&path) {
                suites.extend(crate::testreport::parse_junit(&text));
            }
        }
        if suites.is_empty() {
            let message = "No fresh test reports found. Run the tests first.".to_string();
            self.test_results_error = Some(message.clone());
            return Err(message);
        }
        self.test_suites = suites;
        Ok(())
    }

    /// Where Gradle writes this module's unit-test XML reports.
    pub fn test_results_directory(&self) -> PathBuf {
        let module = self
            .configs
            .get(self.selected_config)
            .map(|config| config.module.clone())
            .unwrap_or_default();
        // The synced model knows where each module really lives (remapped
        // build dirs included): never reconstruct the path from the Gradle
        // name when the model has the answer.
        if let SyncState::Ready { model, .. } = &self.sync {
            if let Some(variant) = model
                .variants
                .iter()
                .find(|variant| variant.module_path == module)
            {
                return variant
                    .module_dir
                    .join("build")
                    .join("test-results");
            }
        }
        let module_dir = module.trim_start_matches(':').replace(':', "\\");
        self.project
            .clone()
            .unwrap_or_default()
            .join(module_dir)
            .join("build")
            .join("test-results")
    }

    /// Toggle the editor theme (RS-017) and return the new light value.
    pub fn toggle_editor_theme(&mut self) -> bool {
        self.editor_light_theme = !self.editor_light_theme;
        self.theme_dirty = true;
        self.banner = Some(Banner::Info(format!(
            "Editor theme: {}",
            if self.editor_light_theme { "light" } else { "dark" }
        )));
        self.editor_light_theme
    }

    pub fn gradle_tasks_loading(&self) -> bool {
        self.gradle_tasks_rx.is_some()
    }

    pub fn dependencies_loading(&self) -> bool {
        self.dependencies_rx.is_some()
    }

    pub fn reload_gradle_tasks(&mut self) {
        self.gradle_tasks_rx = None;
        self.open_gradle_tasks();
    }

    /// Load the dependency list for the selected module in the background.
    pub fn open_dependencies(&mut self) {
        if self.dependencies_rx.is_some() {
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
        let module = self
            .configs
            .get(self.selected_config)
            .map(|config| config.module.clone())
            .unwrap_or_default();
        let task = if module.is_empty() {
            "dependencies".to_string()
        } else {
            format!("{module}:dependencies")
        };
        let mut command = if cfg!(windows) {
            let mut command = Command::new("cmd.exe");
            command.arg("/C").arg(&wrapper);
            command
        } else {
            Command::new(&wrapper)
        };
        command.arg(&task);
        if self.gradle_offline {
            command.arg("--offline");
        }
        self.dependencies_rx = Some(spawn_output(project, command, |text| {
            if crate::gradleflags::is_offline_failure(&text) {
                let artifacts = crate::gradleflags::missing_cached_artifacts(&text);
                let hint = crate::gradleflags::offline_hint(&artifacts);
                return Err(if hint.is_empty() {
                    "Offline mode: dependencies are missing from the cache.".to_string()
                } else {
                    hint
                });
            }
            let tree = crate::dependencytree::parse(&text);
            Ok(crate::dependencytree::flatten(&tree)
                .into_iter()
                .map(|(depth, name)| {
                    // Normalise coordinates and keep the tree indentation.
                    let label = crate::artifactcoords::parse(&name)
                        .map(|coords| crate::artifactcoords::display(&coords))
                        .unwrap_or(name);
                    format!("{}{}", "  ".repeat(depth), label)
                })
                .collect())
        }));
        self.dependencies_open = true;
    }

    // ------------------------------------------------------- device manager

    /// Refresh device rows through `adb`, restarting a dead server once.
    ///
    /// A restart that fails is reported in `device_error`; an empty list
    /// would otherwise look like "no devices attached" when the real problem
    /// is a dead adb server.
    pub fn refresh_devices_from_sdk(&mut self, adb: &Path) {
        match crate::adb::ensure_adb_running(adb) {
            Ok(_) => match crate::adb::devices_long(adb) {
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
                    // A device stuck on the authorization prompt is named by
                    // serial instead of only showing an "Unauthorized" label.
                    self.device_error = crate::devices::approval_hint(&self.device_infos);
                }
                Err(message) => self.device_error = Some(message),
            },
            Err(message) => {
                self.device_error = Some(message);
                self.devices_loaded = false;
            }
        }
    }

    /// Re-read SDK, devices and AVDs for the Device Manager.
    pub fn refresh_device_manager(&mut self) {
        self.refresh_device_manager_from(None);
    }

    /// Re-read the Device Manager using an explicit SDK root, or the
    /// environment when `explicit` is `None`.
    fn refresh_device_manager_from(&mut self, explicit: Option<&Path>) {
        self.device_manager_error = None;
        match crate::sdk::discover(explicit) {
            Ok(location) => {
                self.sdk_location = Some(location);
                self.sdk_error = None;
                self.refresh_sdk_install_plan();
            }
            Err(message) => {
                self.sdk_location = None;
                self.sdk_error = Some(message);
                self.sdk_install_plan = None;
                return;
            }
        }
        let sdk = self.sdk_location.clone().unwrap();
        if let Some(adb) = sdk.adb.clone() {
            self.refresh_devices_from_sdk(&adb);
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

    /// Recompute the install plan for the requested SDK package.
    ///
    /// Uses the SDK discovered by the Device Manager, a rough download size for
    /// the package and the free space on the SDK's drive. The plan carries the
    /// license and disk blockers the dialog shows.
    pub fn refresh_sdk_install_plan(&mut self) {
        self.sdk_install_plan = self.build_sdk_install_plan();
    }

    fn build_sdk_install_plan(&self) -> Option<crate::sdk::InstallPlan> {
        let sdk = self.sdk_location.as_ref()?;
        let package = self.sdk_install_package.trim();
        if package.is_empty() {
            return None;
        }
        let required = estimated_install_bytes(package);
        let available = free_disk_bytes(&sdk.root).unwrap_or(0);
        Some(crate::sdk::plan_install(
            &sdk.root,
            package,
            self.sdk_install_version.as_deref(),
            required,
            available,
        ))
    }

    /// Run the planned `sdkmanager` install in a hidden process.
    ///
    /// Refuses while the plan has blockers: licenses are accepted by the user
    /// in a terminal, never by this action.
    pub fn run_sdk_install(&mut self) -> Result<(), String> {
        let Some(plan) = self.sdk_install_plan.clone() else {
            return Err("No SDK install plan; refresh the Device Manager first.".to_string());
        };
        if !plan.blockers.is_empty() {
            return Err(plan.blockers.join("; "));
        }
        if plan.args.is_empty() {
            return Err(format!("{} is already installed.", plan.package));
        }
        let Some(sdk) = self.sdk_location.as_ref() else {
            return Err("No Android SDK configured".to_string());
        };
        let Some(sdkmanager) = sdk.sdkmanager.clone() else {
            return Err("sdkmanager was not found in the SDK".to_string());
        };
        let mut command = if cfg!(windows)
            && matches!(
                sdkmanager
                    .extension()
                    .and_then(|extension| extension.to_str()),
                Some("bat" | "cmd")
            )
        {
            let mut command = Command::new("cmd.exe");
            command.arg("/C").arg(&sdkmanager);
            command
        } else {
            Command::new(&sdkmanager)
        };
        command
            .args(&plan.args)
            .stdin(Stdio::null())
            .stdout(Stdio::piped())
            .stderr(Stdio::piped());
        crate::processext::hide_window(&mut command);
        let output = command
            .output()
            .map_err(|error| format!("Could not run sdkmanager: {error}"))?;
        let mut text = String::from_utf8_lossy(&output.stdout).to_string();
        text.push_str(&String::from_utf8_lossy(&output.stderr));
        if !output.status.success() {
            return Err(format!(
                "sdkmanager failed: {}",
                text.lines().last().unwrap_or("unknown error")
            ));
        }
        self.refresh_sdk_install_plan();
        self.banner = Some(Banner::Info(format!("Installed {}.", plan.package)));
        Ok(())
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

    /// Apply one boot outcome to its launch and to the banner.
    ///
    /// A timeout or adb error becomes a `Failed` launch with the readable
    /// `BootOutcome::error()` text, so the state never stays `Booting`.
    pub fn apply_boot_outcome(&mut self, avd: &str, outcome: crate::emulator::BootOutcome) {
        match outcome.error() {
            Some(error) => {
                self.banner = Some(Banner::Error(error.clone()));
                if let Some((launch, _)) = self
                    .emulator_processes
                    .iter_mut()
                    .find(|(launch, _)| launch.avd == avd)
                {
                    launch.apply(crate::emulator::EmulatorEvent::Error(error));
                }
            }
            None => {
                if let Some((launch, _)) = self
                    .emulator_processes
                    .iter_mut()
                    .find(|(launch, _)| launch.avd == avd)
                {
                    launch.apply(crate::emulator::EmulatorEvent::BootCompleted);
                }
            }
        }
    }

    /// Wait (bounded) for one emulator to boot with an injected poll.
    ///
    /// The poll receives the serial and returns `getprop sys.boot_completed`
    /// output. The outcome is applied to the launch and banner.
    pub fn wait_for_emulator_boot_with(
        &mut self,
        avd: &str,
        serial: &str,
        timeout: std::time::Duration,
        poll_interval: std::time::Duration,
        poll: impl FnMut(&str) -> Result<String, String>,
    ) -> crate::emulator::BootOutcome {
        let outcome = crate::emulator::wait_for_boot(serial, timeout, poll_interval, poll);
        self.apply_boot_outcome(avd, outcome.clone());
        outcome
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
        // Accept a pasted "host:port" in the host field.
        let (mut host, mut port_text) = (
            self.wireless_host.trim().to_string(),
            self.wireless_pair_port.trim().to_string(),
        );
        if port_text.is_empty() {
            if let Some((parsed_host, parsed_port)) = crate::ipaddr::parse_host_port(&host) {
                host = parsed_host;
                port_text = parsed_port.to_string();
            }
        }
        let port: u16 = port_text
            .parse()
            .map_err(|_| "Pairing port must be a number.".to_string())?;
        let input = crate::wireless::PairingInput {
            host,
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
        let (mut host, mut port_text) = (
            self.wireless_host.trim().to_string(),
            self.wireless_connect_port.trim().to_string(),
        );
        if port_text.is_empty() {
            if let Some((parsed_host, parsed_port)) = crate::ipaddr::parse_host_port(&host) {
                host = parsed_host;
                port_text = parsed_port.to_string();
            }
        }
        let port: u16 = port_text
            .parse()
            .map_err(|_| "Connection port must be a number.".to_string())?;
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
        let profile = self
            .avd_wizard_profiles
            .get(self.avd_wizard_profile)
            .cloned()
            .ok_or_else(|| "Choose a hardware profile.".to_string())?;
        // Honour the image picked in the list while it still matches the
        // API/ABI filters; otherwise the filters pick the first match.
        let selected = self
            .avd_wizard_images
            .get(self.avd_wizard_image)
            .filter(|image| {
                crate::avd::filter_images(
                    std::slice::from_ref(*image),
                    &self.avd_wizard_api,
                    &self.avd_wizard_abi,
                )
                .len()
                    == 1
            })
            .cloned();
        let images = match selected {
            Some(image) => vec![image],
            None => self.avd_wizard_images.clone(),
        };
        let new = crate::avd::create_config(
            &name,
            &images,
            &self.avd_wizard_api,
            &self.avd_wizard_abi,
            self.avd_wizard_ram,
            self.avd_wizard_cores,
            &profile,
        )?;
        if let Some(index) = self
            .avd_wizard_images
            .iter()
            .position(|image| image == &new.image)
        {
            self.avd_wizard_image = index;
        }
        let avd_dir = self.avd_home.join(format!("{name}.avd"));
        let ini_path = self.avd_home.join(format!("{name}.ini"));
        if avd_dir.exists() || ini_path.exists() {
            return Err(format!("An AVD named {name} already exists."));
        }
        fs::create_dir_all(&avd_dir)
            .map_err(|e| format!("Could not create {}: {e}", avd_dir.display()))?;
        fs::write(avd_dir.join("config.ini"), &new.config)
            .map_err(|e| format!("Could not write config.ini: {e}"))?;
        let ini = format!(
            "avd.ini.encoding=UTF-8\npath={}\npath.rel=avd\\{name}.avd\ntarget={}\n",
            avd_dir.display(),
            new.image.api
        );
        fs::write(&ini_path, ini).map_err(|e| format!("Could not write {name}.ini: {e}"))?;
        self.banner = Some(Banner::Info(format!(
            "Created {name} with {} ({}, {}).",
            new.image.api, new.image.variant, new.image.abi
        )));
        self.avd_wizard_open = false;
        // Only re-read devices when an SDK session already exists; a headless
        // test never touches the real one.
        if self.sdk_location.is_some() {
            self.refresh_device_manager();
        }
        Ok(())
    }

    /// Wipe the named AVD's writable data after an explicit confirmation.
    ///
    /// Destructive: the typed text must equal the AVD name and the emulator
    /// must be stopped. Only the AVD's known userdata images and snapshots are
    /// removed (`config.ini` stays), and the banner reports how many entries
    /// went away and whether the post-wipe check verified it.
    pub fn wipe_avd(&mut self) -> Result<(), String> {
        let avd = self.avd_wipe_name.trim().to_string();
        if let Err(message) = crate::avdwipe::confirm(&avd, &self.avd_wipe_typed) {
            self.banner = Some(Banner::Error(message.clone()));
            return Err(message);
        }
        let avd_dir = self.avd_home.join(format!("{avd}.avd"));
        let running = self.emulator_running(&avd);
        match crate::avdwipe::wipe(&avd, &avd_dir, running) {
            Ok(outcome) => {
                self.banner = Some(Banner::Info(format!(
                    "{avd}: {} file(s) removed, {}.",
                    outcome.removed,
                    if outcome.verified {
                        "verified"
                    } else {
                        "leftovers remain"
                    }
                )));
                self.avd_wipe_outcome = Some(outcome);
                Ok(())
            }
            Err(message) => {
                self.banner = Some(Banner::Error(message.clone()));
                Err(message)
            }
        }
    }

    /// Record the selected device: start, stop, pull and save one MP4.
    ///
    /// Refuses without a device. The pulled file is re-checked as a playable
    /// MP4; an unplayable pull keeps the session at
    /// [`crate::sessionrecord::Phase::Pulled`] for [`Self::retry_recording_save`].
    pub fn record_device_session(&mut self) -> Result<(), String> {
        let Some(serial) = self.selected_device.clone() else {
            return Err("Select a device first.".to_string());
        };
        let project = self.project.clone().unwrap_or_else(|| PathBuf::from("."));
        let stamp = std::time::SystemTime::now()
            .duration_since(std::time::UNIX_EPOCH)
            .map(|elapsed| elapsed.as_millis().to_string())
            .unwrap_or_else(|_| "session".to_string());
        let local = project
            .join("recordings")
            .join(crate::sessionrecord::local_name(&stamp));
        if let Some(parent) = local.parent() {
            fs::create_dir_all(parent).map_err(|e| format!("{}: {e}", parent.display()))?;
        }
        let mut session = crate::sessionrecord::Session::new(
            &serial,
            crate::sessionrecord::default_remote(),
            &local.to_string_lossy(),
        );
        let adb = self
            .sdk_location
            .as_ref()
            .and_then(|sdk| sdk.adb.clone())
            .unwrap_or_else(|| PathBuf::from("adb"));
        let bitrate = {
            let value = self.record_bitrate.trim().to_string();
            if value.is_empty() {
                None
            } else {
                Some(value)
            }
        };
        let time_limit = if self.record_time_limit > 0 {
            Some(self.record_time_limit)
        } else {
            None
        };
        // The size gate only has to be non-zero here; the real pulled file is
        // validated as an MP4 right after.
        let result = crate::sessionrecord::run_session(
            &mut session,
            bitrate.as_deref(),
            time_limit,
            1,
            |args| run_adb_args(&adb, args),
        );
        match result {
            Ok(_) => {
                // run_session accepted the placeholder size; re-open the same
                // file through the byte check so a bad pull stays retryable.
                session.phase = crate::sessionrecord::Phase::Pulled;
                match session.save_file() {
                    Ok(path) => {
                        self.record_phase = session.phase;
                        self.record_saved_path = Some(path.clone());
                        self.record_error = None;
                        self.record_session = Some(session);
                        self.banner = Some(Banner::Info(format!("Recording saved: {path}")));
                        Ok(())
                    }
                    Err(message) => {
                        self.record_phase = session.phase;
                        self.record_session = Some(session);
                        self.record_error = Some(message.clone());
                        self.banner = Some(Banner::Error(message.clone()));
                        Err(message)
                    }
                }
            }
            Err(message) => {
                self.record_phase = session.phase;
                self.record_session = Some(session);
                self.record_error = Some(message.clone());
                self.banner = Some(Banner::Error(message.clone()));
                Err(message)
            }
        }
    }

    /// Re-check the pulled recording and save it once it is a playable MP4.
    pub fn retry_recording_save(&mut self) -> Result<(), String> {
        let Some(mut session) = self.record_session.take() else {
            return Err("No pulled recording to save.".to_string());
        };
        match session.save_file() {
            Ok(path) => {
                self.record_phase = session.phase;
                self.record_saved_path = Some(path.clone());
                self.record_error = None;
                self.record_session = Some(session);
                self.banner = Some(Banner::Info(format!("Recording saved: {path}")));
                Ok(())
            }
            Err(message) => {
                self.record_phase = session.phase;
                self.record_session = Some(session);
                self.record_error = Some(message.clone());
                self.banner = Some(Banner::Error(message.clone()));
                Err(message)
            }
        }
    }

    /// Playback arguments for the saved recording, without opening it.
    pub fn recording_playback_args(&self) -> Option<Vec<String>> {
        self.record_saved_path
            .as_deref()
            .map(crate::sessionrecord::playback_args)
    }

    /// Open the saved recording in the system player.
    pub fn play_recording(&mut self) -> Result<(), String> {
        let args = self
            .recording_playback_args()
            .ok_or_else(|| "No saved recording to play.".to_string())?;
        let (program, rest) = args
            .split_first()
            .ok_or_else(|| "No player command.".to_string())?;
        let mut process = Command::new(program);
        process
            .args(rest)
            .stdin(Stdio::null())
            .stdout(Stdio::null())
            .stderr(Stdio::null());
        crate::processext::hide_window(&mut process);
        process
            .status()
            .map_err(|e| format!("Could not open the recording: {e}"))?;
        Ok(())
    }

    /// Package id of the active run configuration or variant.
    fn app_package(&self) -> Result<String, String> {
        self.configs
            .get(self.selected_config)
            .map(|config| config.application_id.clone())
            .filter(|package| !package.trim().is_empty())
            .or_else(|| {
                self.active_variant()
                    .map(|variant| variant.application_id.clone())
                    .filter(|package| !package.is_empty())
            })
            .ok_or_else(|| "Sync the project first.".to_string())
    }

    /// Text of the app manifest, from the active variant or the project scan.
    fn app_manifest_text(&self) -> Result<String, String> {
        let text = self
            .active_variant()
            .and_then(|variant| {
                variant
                    .manifests
                    .iter()
                    .find(|path| path.to_string_lossy().ends_with("AndroidManifest.xml"))
                    .and_then(|path| fs::read_to_string(path).ok())
            })
            .or_else(|| {
                self.project_source_files()
                    .into_iter()
                    .find(|(path, _)| path.ends_with("AndroidManifest.xml"))
                    .map(|(_, text)| text)
            });
        text.ok_or_else(|| "No AndroidManifest.xml found.".to_string())
    }

    /// The APK a deployment sends: the loaded one, else a built artifact.
    fn apk_for_deploy(&self) -> Result<PathBuf, String> {
        self.apk_path
            .clone()
            .or_else(|| {
                self.artifacts
                    .iter()
                    .find(|artifact| artifact.path.to_ascii_lowercase().ends_with(".apk"))
                    .map(|artifact| PathBuf::from(&artifact.path))
            })
            .ok_or_else(|| "Build an APK first.".to_string())
    }

    /// The SDK adb when discovered, else `adb` from PATH.
    fn adb_path(&self) -> PathBuf {
        self.sdk_location
            .as_ref()
            .and_then(|sdk| sdk.adb.clone())
            .unwrap_or_else(|| PathBuf::from("adb"))
    }

    /// Pids of child processes this Studio owns.
    fn helper_pids(&self) -> Vec<u32> {
        let mut pids = Vec::new();
        if let Some(run) = &self.run {
            if run.is_running() && run.pid != 0 {
                pids.push(run.pid);
            }
        }
        if let Some(pid) = self.gradle_run_pid {
            pids.push(pid);
        }
        for (_, child) in &self.emulator_processes {
            pids.push(child.id());
        }
        for (_, child) in &self.mirror_processes {
            pids.push(child.id());
        }
        pids.sort_unstable();
        pids.dedup();
        pids
    }

    /// Memory of this process and the helpers it owns.
    pub fn resource_usage(&self) -> ResourceUsage {
        let (ide_private_bytes, ide_working_set_bytes) =
            process_memory(std::process::id()).unwrap_or((0, 0));
        let pids = self.helper_pids();
        let helper_working_set_bytes = pids
            .iter()
            .filter_map(|pid| process_memory(*pid))
            .map(|(_, working)| working)
            .sum();
        ResourceUsage {
            ide_private_bytes,
            ide_working_set_bytes,
            helper_processes: pids.len(),
            helper_working_set_bytes,
        }
    }

    /// Background work currently running, for the Monitor.
    pub fn active_workers(&self) -> usize {
        let mut workers = 0;
        if self.sync.is_running() {
            workers += 1;
        }
        if self.find_in_files.searching {
            workers += 1;
        }
        if self.run.as_ref().map(|run| run.is_running()).unwrap_or(false) {
            workers += 1;
        }
        if self.gradle_run_rx.is_some() {
            workers += 1;
        }
        if self.lsp.is_some() {
            workers += 1;
        }
        if self.boot_wait_rx.is_some() {
            workers += 1;
        }
        workers
    }

    /// Install the built APK on the selected devices and record each outcome.
    ///
    /// Runs the before-launch gate first when tasks are selected. One device
    /// failing does not stop the others; the banner summarises the rows.
    pub fn deploy_to_devices(&mut self, serials: &[String]) -> Result<(), String> {
        if !self.prelaunch_chosen.is_empty() {
            self.run_prelaunch_gate()?;
        }
        let apk = self.apk_for_deploy()?;
        let adb = self.adb_path();
        let targets: Vec<crate::multidevice::DeviceTarget> = self
            .device_infos
            .iter()
            .map(|info| crate::multidevice::DeviceTarget {
                serial: info.serial.clone(),
                api: info.api_level.unwrap_or(0),
                abi: String::new(),
            })
            .collect();
        let apk_text = apk.to_string_lossy().to_string();
        let outcomes = crate::multidevice::deploy(
            &targets,
            serials,
            0,
            "",
            &apk_text,
            |serial, apk| {
                let args = vec![
                    "adb".to_string(),
                    "-s".to_string(),
                    serial.to_string(),
                    "install".to_string(),
                    "-r".to_string(),
                    apk.to_string(),
                ];
                run_adb_args(&adb, &args)
            },
        );
        if outcomes.is_empty() {
            return Err("No compatible devices selected.".to_string());
        }
        let failed = outcomes
            .iter()
            .any(|outcome| outcome.status == "failed");
        self.banner = Some(Banner::Info(crate::multidevice::summary(&outcomes)));
        self.multi_device_outcomes = outcomes;
        if failed {
            Err("Some devices failed to install.".to_string())
        } else {
            Ok(())
        }
    }

    /// Run the selected before-launch tasks and gate deployment on them.
    pub fn run_prelaunch_gate(&mut self) -> Result<(), String> {
        let tasks = self.prelaunch_tasks.clone();
        let chosen = self.prelaunch_chosen.clone();
        let gate = crate::prelaunch::execute_gate(&tasks, &chosen, |task| {
            run_shell_args(&task.command)
        });
        let message = gate.message();
        self.banner = Some(if gate.allows() {
            Banner::Info(message.clone())
        } else {
            Banner::Error(message.clone())
        });
        self.prelaunch_gate = Some(gate.clone());
        if gate.allows() {
            Ok(())
        } else {
            Err(message)
        }
    }

    /// Resolve the configured activity in the manifest and launch it.
    pub fn launch_configured_activity(&mut self) -> Result<(), String> {
        let serial = self
            .selected_device
            .clone()
            .ok_or_else(|| "Select a device first.".to_string())?;
        let package = self.app_package()?;
        let manifest = self.app_manifest_text()?;
        let plan = crate::launchactivity::launch_plan(
            &serial,
            &package,
            &self.launch_activity_name,
            &manifest,
            &[],
        )?;
        let adb = self.adb_path();
        let mut args = vec!["adb".to_string()];
        args.extend(plan.args.clone());
        run_adb_args(&adb, &args)?;
        self.banner = Some(Banner::Info(format!("Launched {}", plan.component)));
        self.launch_plan = Some(plan);
        Ok(())
    }

    /// Deliver the configured deep link and verify the resumed activity.
    pub fn deliver_deep_link(&mut self) -> Result<(), String> {
        let serial = self
            .selected_device
            .clone()
            .ok_or_else(|| "Select a device first.".to_string())?;
        let package = self.app_package()?;
        let manifest = self.app_manifest_text()?;
        let delivery = crate::deeplink::delivery(
            &manifest,
            &serial,
            &self.deep_link_uri,
            Some(&package),
        )?;
        self.run_adb_command(&delivery.command)?;
        let dump = self.run_adb_command(&format!(
            "adb -s {serial} shell dumpsys activity activities"
        ))?;
        let check = crate::deeplink::check_delivery(&delivery, &dump);
        let handled = matches!(&check, crate::deeplink::DeliveryCheck::Handled);
        let message = match &check {
            crate::deeplink::DeliveryCheck::Handled => format!(
                "{} handled by {}",
                delivery.uri,
                delivery.activity.clone().unwrap_or_default()
            ),
            crate::deeplink::DeliveryCheck::OtherActivity(activity) => format!(
                "{} opened {activity} instead of the declared handler.",
                delivery.uri
            ),
            crate::deeplink::DeliveryCheck::Unknown => format!(
                "Could not verify which activity handled {}.",
                delivery.uri
            ),
        };
        self.banner = Some(if handled {
            Banner::Info(message.clone())
        } else {
            Banner::Error(message.clone())
        });
        self.deep_link_delivery = Some(delivery);
        self.deep_link_check = Some(check);
        if handled {
            Ok(())
        } else {
            Err(message)
        }
    }

    /// Install the APK without launching the app.
    pub fn deploy_only_to_device(&mut self) -> Result<(), String> {
        let serial = self
            .selected_device
            .clone()
            .ok_or_else(|| "Select a device first.".to_string())?;
        let apk = self.apk_for_deploy()?;
        let package = self.app_package()?;
        let deployed = crate::deployonly::deploy(
            &serial,
            &apk.to_string_lossy(),
            &package,
            |command| self.run_adb_command(command),
        )?;
        self.banner = Some(Banner::Info(format!(
            "Installed {} ({}) - app left stopped.",
            deployed.package, deployed.artifact
        )));
        self.deploy_only_result = Some(deployed);
        Ok(())
    }

    /// Simulate a low battery on the selected device and restore it.
    ///
    /// Captures the guest state, applies the override, verifies it, then
    /// restores and verifies the original - even when applying failed, so a
    /// device is never left at the simulated level. Refuses without a device.
    pub fn simulate_low_battery(&mut self) -> Result<(), String> {
        let Some(serial) = self.selected_device.clone() else {
            return Err("Select a device first.".to_string());
        };
        self.battery_captured = None;
        self.battery_error = None;
        let level = self.battery_level;
        match crate::batterycontrol::run_simulation(&serial, level, |command| {
            self.run_adb_command(command)
        }) {
            Ok(original) => {
                self.battery_captured = Some(original.clone());
                self.banner = Some(Banner::Info(format!(
                    "Battery override restored (original {}%).",
                    original.battery.level
                )));
                Ok(())
            }
            Err(message) => {
                self.battery_error = Some(message.clone());
                self.banner = Some(Banner::Error(message.clone()));
                Err(message)
            }
        }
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
                self.coverage_xml = Some(xml);
                // Bind the report to the revisions it was loaded at: an edit
                // afterwards may move lines and must not keep old colors.
                self.coverage_versions = self
                    .tabs
                    .iter()
                    .map(|doc| (doc.path.clone(), doc.version))
                    .collect();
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

    /// Per-line coverage for `path` from the loaded JaCoCo report.
    ///
    /// This is the gutter's source: `coverage::parse_lines` over the stored
    /// XML, then `coverage::for_source` to match the file name. Empty when no
    /// report is loaded or the report has no entry for the file.
    pub fn coverage_lines_for(&self, path: &str) -> Vec<crate::coverage::LineCoverage> {
        let Some(xml) = self.coverage_xml.as_deref() else {
            return Vec::new();
        };
        // A buffer that changed since the report was loaded may have moved
        // lines; painting its gutter would attribute coverage to the wrong
        // source line, so nothing is shown until a fresh report is loaded.
        let bound_path = Path::new(path);
        if let Some((_, bound)) = self
            .coverage_versions
            .iter()
            .find(|(bound, _)| bound == bound_path)
        {
            let current = self
                .tabs
                .iter()
                .find(|doc| doc.path == bound_path)
                .map(|doc| doc.version);
            if current != Some(*bound) {
                return Vec::new();
            }
        }
        let files = crate::coverage::parse_lines(xml);
        crate::coverage::for_source(&files, path)
            .map(|file| file.lines.clone())
            .unwrap_or_default()
    }

    /// Add or replace a custom file template from editor text.
    ///
    /// Returns the number of templates known afterwards. A template with the
    /// same name is replaced so the list cannot hold two rows that look alike.
    pub fn add_file_template(&mut self, text: &str) -> usize {
        let template = crate::filetemplate::parse(text);
        let name = template.name.clone();
        self.file_templates
            .retain(|existing| !existing.name.eq_ignore_ascii_case(&name));
        self.file_templates.push(template);
        self.file_templates.len()
    }

    /// Create a file from the chosen template in the open project.
    ///
    /// Renders `filetemplate::generate` and writes its `path` and `content`.
    /// Refuses an existing target instead of overwriting it.
    pub fn create_from_template(&mut self) -> Result<String, String> {
        let Some(project) = self.project.clone() else {
            return Err("Open a project first.".to_string());
        };
        let template = crate::filetemplate::find(&self.file_templates, &self.file_template_name)
            .ok_or_else(|| format!("No template named {}.", self.file_template_name))?;
        let generated = crate::filetemplate::generate(
            template,
            &self.file_template_package,
            &self.file_template_class,
            &self.file_template_values,
            &project.display().to_string(),
        )?;
        let path = PathBuf::from(&generated.path);
        if path.exists() {
            return Err(format!("{} already exists.", path.display()));
        }
        if let Some(parent) = path.parent() {
            fs::create_dir_all(parent).map_err(|e| format!("{}: {e}", parent.display()))?;
        }
        fs::write(&path, generated.content).map_err(|e| format!("{}: {e}", path.display()))?;
        self.request_file(&path);
        Ok(path.display().to_string())
    }

    /// Rename an AVD and refresh the local AVD list.
    pub fn rename_avd(&mut self, old: &str, new: &str) -> Result<(), String> {
        let outcome = crate::avdrename::apply(
            &self.avd_home.to_string_lossy(),
            old,
            new,
        )?;
        self.avd_names = avd_names_in(&self.avd_home);
        self.banner = Some(Banner::Info(format!(
            "Renamed AVD {old} to {new} ({} identity file(s) updated).",
            outcome.updated.len()
        )));
        Ok(())
    }

    /// Apply the next rotation and verify the guest accepted it.
    ///
    /// Executes `devicerotate::command`, reads back the pinned rotation,
    /// sensor state and display bounds, and keeps the new label only when
    /// `devicerotate::applied` confirms them.
    pub fn apply_rotation(&mut self) -> Result<(), String> {
        let Some(serial) = self.selected_device.clone() else {
            return Err("Select a device first.".to_string());
        };
        let rotation = crate::devicerotate::next(rotation_from_label(&self.rotation_name));
        let command = crate::devicerotate::command(&serial, rotation);
        if let Err(message) = self.run_device_shell(&command) {
            self.rotation_error = Some(message.clone());
            self.banner = Some(Banner::Error(message.clone()));
            return Err(message);
        }
        let user = self.run_adb_command(&crate::devicerotate::query_command(&serial))?;
        let sensor = self.run_adb_command(&crate::devicerotate::sensor_query_command(&serial))?;
        let display = self.run_adb_command(&crate::devicerotate::display_query_command(&serial))?;
        // The dump shows the rotated bounds; applied() wants the natural ones.
        let reported = crate::devicerotate::parse_bounds(&display).unwrap_or((0, 0));
        let bounds = match rotation {
            crate::devicerotate::Rotation::Landscape
            | crate::devicerotate::Rotation::ReverseLandscape => (reported.1, reported.0),
            _ => reported,
        };
        let report = crate::devicerotate::GuestReport {
            user_rotation: &user,
            accelerometer: &sensor,
            dumpsys: &display,
        };
        match crate::devicerotate::applied(&report, rotation, bounds) {
            Ok(()) => {
                self.rotation_name = crate::devicerotate::label(rotation).to_string();
                self.rotation_error = None;
                self.banner = Some(Banner::Info(format!(
                    "Rotated {} to {}.",
                    serial,
                    self.rotation_name
                )));
                Ok(())
            }
            Err(message) => {
                self.rotation_error = Some(message.clone());
                self.banner = Some(Banner::Error(message.clone()));
                Err(message)
            }
        }
    }

    /// Run one `adb ...` shell command line with the resolved adb path.
    ///
    /// The path is quoted only when it contains a space: `cmd /C` treats a
    /// leading quoted token specially, so an unnecessary quote would break the
    /// command.
    fn run_device_shell(&mut self, command: &str) -> Result<(), String> {
        let adb = self.adb_path();
        let adb_text = adb.display().to_string();
        let adb_text = if adb_text.contains(' ') {
            format!("\"{adb_text}\"")
        } else {
            adb_text
        };
        let replaced = command.replace("adb ", &format!("{adb_text} "));
        run_shell_line(&replaced)
    }

    /// Install a split APK set as one `install-multiple` operation.
    ///
    /// Splits are derived from the APK file names, filtered for this device by
    /// `splitinstall::operation`, run hidden and confirmed from adb's output.
    pub fn install_split_apks(&mut self, apks: &[String]) -> Result<(), String> {
        let Some(serial) = self.selected_device.clone() else {
            return Err("Select a device first.".to_string());
        };
        let splits: Vec<crate::splitinstall::SplitApk> = apks
            .iter()
            .map(|path| crate::splitinstall::SplitApk {
                name: Path::new(path)
                    .file_stem()
                    .and_then(|stem| stem.to_str())
                    .unwrap_or(path)
                    .to_string(),
                path: path.clone(),
                size: 0,
            })
            .collect();
        let operation = crate::splitinstall::operation(
            &splits,
            &serial,
            &self.split_abi,
            &self.split_density,
            &self.split_language,
        )?;
        let adb = self.adb_path();
        let output = run_adb_args_output(&adb, &operation.args)?;
        operation.confirm(&output).map_err(|message| {
            self.banner = Some(Banner::Error(message.clone()));
            message
        })?;
        self.banner = Some(Banner::Info(format!(
            "Installed {} split(s) on {serial}.",
            operation.splits.len()
        )));
        Ok(())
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

    /// Resolve the JSON path query in the active JSON buffer (Ctrl+Alt+Shift+J).
    pub fn resolve_json_path(&mut self) {
        let result = self
            .doc()
            .filter(|doc| doc.extension() == "json")
            .and_then(|doc| {
                crate::jsonpointer::resolve(&doc.text, self.json_path_query.trim())
            })
            .unwrap_or_else(|| "No value at this path".to_string());
        self.json_path_result = result;
    }

    // ------------------------------------------------------- layout editor

    /// Select one element from the layout tree/preview and load its attributes.
    ///
    /// The code editor follows the shared selection: its caret focuses the
    /// element's `[start, end)` XML range, so the tree, the canvas and the
    /// source all point at the same element.
    pub fn select_layout_element(&mut self, index: usize) {
        self.layout_editor.select(index);
        if let Some((start, end)) = self.layout_editor.selected_xml_range() {
            if let Some(doc) = self.doc_mut() {
                doc.set_caret(end, start);
            }
        }
        self.sync_layout_attributes();
    }

    fn sync_layout_attributes(&mut self) {
        let element = self.layout_editor.selected().cloned();
        let text = self.doc().map(|doc| doc.text.clone());
        let (Some(element), Some(text)) = (element, text) else {
            self.layout_attr_text.clear();
            self.layout_attr_padding.clear();
            self.layout_attr_orientation.clear();
            self.layout_attr_id.clear();
            self.layout_attr_margin.clear();
            self.layout_attr_width.clear();
            self.layout_attr_height.clear();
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
        self.layout_attr_id = value("android:id");
        self.layout_attr_margin = value("android:layout_margin");
        self.layout_attr_width = value("android:layout_width");
        self.layout_attr_height = value("android:layout_height");
    }

    /// Replace one attribute of the selected element as one undo step.
    ///
    /// The value is checked against the widget's declared [`ValueType`]
    /// (falling back to the untyped rule for attributes the inspector does not
    /// type yet), and the source change is also appended to
    /// [`Self::layout_edit_history`] so a run of edits can be undone together.
    ///
    /// [`ValueType`]: crate::layout_props::ValueType
    pub fn apply_layout_attribute(&mut self, name: &str, value: &str) -> Result<(), String> {
        let Some(element) = self.layout_editor.selected().cloned() else {
            return Err("Select an element first.".to_string());
        };
        let typed = crate::layout_props::typed_for(&element.tag);
        match typed.iter().find(|(attribute, _)| attribute == name) {
            Some((_, ty)) => crate::layout_props::validate_typed(name, value, ty)?,
            None => crate::layout_props::validate(name, value)?,
        }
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
        doc.text = new.clone();
        let (caret, anchor) = (doc.caret, doc.anchor);
        doc.set_caret(caret, anchor);
        let after = doc.caret_state();
        doc.record_command(&old, before, after);
        let path = doc.path.clone();
        if self.layout_edit_history_doc.as_ref() != Some(&path) {
            self.layout_edit_history.clear();
            self.layout_edit_history_doc = Some(path);
        }
        if self.layout_edit_history.len() >= LAYOUT_EDIT_HISTORY_LIMIT {
            self.layout_edit_history.remove(0);
        }
        self.layout_edit_history.push((old, new));
        Ok(())
    }

    /// Undo the newest `count` layout attribute edits as one document undo step.
    ///
    /// Uses [`crate::layout_props::undo_edits`] over the history this module
    /// owns. Each edit is reverted only where the document still contains its
    /// result, so unrelated edits elsewhere in the document are preserved.
    /// Returns how many edits were reverted.
    pub fn undo_layout_edits(&mut self, count: usize) -> usize {
        let Some(path) = self.doc().map(|doc| doc.path.clone()) else {
            return 0;
        };
        if self.layout_edit_history_doc.as_ref() != Some(&path) {
            return 0;
        }
        let edits = crate::layout_props::undo_edits(&self.layout_edit_history, count);
        if edits.is_empty() {
            return 0;
        }
        let Some(doc) = self.doc_mut() else {
            return 0;
        };
        let mut text = doc.text.clone();
        let mut reverted = 0;
        for (before, after) in &edits {
            match revert_source_edit(&text, before, after) {
                Some(previous) => {
                    text = previous;
                    reverted += 1;
                }
                None => break,
            }
        }
        if reverted > 0 {
            let old = doc.text.clone();
            let before_caret = doc.caret_state();
            doc.text = text;
            let (caret, anchor) = (doc.caret, doc.anchor);
            doc.set_caret(caret, anchor);
            let after_caret = doc.caret_state();
            doc.record_command(&old, before_caret, after_caret);
            let keep = self.layout_edit_history.len() - reverted;
            self.layout_edit_history.truncate(keep);
        }
        reverted
    }

    /// Assign a generated, collision-free id to the selected layout element.
    ///
    /// The id is seeded from the element's tag name and written through the
    /// active-text path, so the change is one undo step. Returns the bare id.
    pub fn assign_layout_id(&mut self) -> Result<String, String> {
        let Some(element) = self.layout_editor.selected().cloned() else {
            return Err("Select an element first.".to_string());
        };
        let Some(doc) = self.doc() else {
            return Err("Open a layout first.".to_string());
        };
        let old = doc.text.clone();
        let path = doc.path.clone();
        let Some(assigned) = crate::xmlattr::assign_id(&old, element.start, &element.tag) else {
            return Err("Could not assign an id to that element.".to_string());
        };
        self.replace_active_text(&path, &old, &assigned.xml);
        self.refresh_layout_elements();
        self.sync_layout_attributes();
        Ok(assigned.id)
    }

    /// Set one margin side on the selected layout element.
    ///
    /// Only the requested side's attribute changes: a whole
    /// `android:layout_margin` and the other sides keep their values. An empty
    /// `value` removes the side. The tag is written through the active-text
    /// path, so the change is one undo step.
    pub fn set_layout_margin(&mut self, side: &str, value: &str) -> Result<(), String> {
        self.refresh_layout_elements();
        let Some(element) = self.layout_editor.selected().cloned() else {
            return Err("Select an element first.".to_string());
        };
        let Some(doc) = self.doc() else {
            return Err("Open a layout first.".to_string());
        };
        let old = doc.text.clone();
        let path = doc.path.clone();
        let tag: String = old
            .chars()
            .skip(element.start)
            .take(element.end.saturating_sub(element.start))
            .collect();
        let updated = crate::layout_props::set_margin(&tag, side, value)?;
        if updated == tag {
            return Ok(());
        }
        let new: String = old
            .chars()
            .take(element.start)
            .chain(updated.chars())
            .chain(old.chars().skip(element.end))
            .collect();
        self.replace_active_text(&path, &old, &new);
        self.sync_layout_attributes();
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

    /// Move the selected layout element by `(dx, dy)` dp and persist it.
    ///
    /// The rectangle is read back from the element's attributes
    /// ([`crate::layout_editor::load`]), dragged and written again, so a canvas
    /// drag survives closing and reopening the layout. Returns an error when
    /// nothing is selected or the element has no stored rectangle yet.
    pub fn move_layout_element(&mut self, dx: f32, dy: f32) -> Result<(), String> {
        self.refresh_layout_elements();
        let Some(element) = self.layout_editor.selected().cloned() else {
            return Err("Select an element first.".to_string());
        };
        let Some(doc) = self.doc() else {
            return Err("Open a layout first.".to_string());
        };
        let old = doc.text.clone();
        let path = doc.path.clone();
        let Some((new, _)) =
            crate::layout_editor::move_and_persist(&old, element.start, dx, dy)
        else {
            return Err("That element has no canvas position yet.".to_string());
        };
        self.replace_active_text(&path, &old, &new);
        self.refresh_layout_elements();
        self.sync_layout_attributes();
        Ok(())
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

    /// Evaluate an expression locally against the selected suspended frame.
    ///
    /// The frame's locals are static text, so literals, arithmetic, string
    /// concatenation and name lookup are answered here. Calls and field
    /// access still need the JDWP Evaluate request.
    pub fn debug_evaluate_local(&mut self, expression: &str) -> Result<String, String> {
        let variables: Vec<(String, String)> = self
            .debug
            .variables
            .iter()
            .map(|variable| (variable.name.clone(), variable.value.clone()))
            .collect();
        let text = crate::evaluateexpr::evaluate_in_frame(expression, &variables)?;
        self.debug.evaluation = Some(format!("{text} (local)"));
        Ok(text)
    }

}

/// AVD names installed in the SDK, from `emulator -list-avds`.
fn list_avds(emulator: &Path) -> Result<Vec<String>, String> {
    let mut command = Command::new(emulator);
    command.arg("-list-avds");
    crate::processext::hide_window(&mut command);
    let output = command
        .output()
        .map_err(|e| format!("could not run emulator: {e}"))?;
    if !output.status.success() {
        return Err(format!(
            "emulator -list-avds failed: {}",
            String::from_utf8_lossy(&output.stderr).trim()
        ));
    }
    let mut names: Vec<String> = String::from_utf8_lossy(&output.stdout)
        .lines()
        .map(str::trim)
        .filter(|line| !line.is_empty() && !line.starts_with('[') && !line.contains("INFO"))
        .map(str::to_string)
        .collect();
    crate::sortnatural::sort(&mut names);
    Ok(names)
}

/// A few built-in hardware profiles, in the emulator's devices XML shape.
const DEFAULT_HARDWARE_PROFILES: &str = r#"<devices>
  <device id="pixel_10a" name="Pixel 10a" width="1080" height="2424" density="420"></device>
  <device id="medium_phone" name="Medium Phone"><skin width="1080" height="2400" density="420"></skin></device>
  <device id="tablet" name="Tablet" width="1600" height="2560" density="320"></device>
</devices>"#;

/// AVD names in `home`, from `<name>.avd` directories, naturally sorted.
fn avd_names_in(home: &Path) -> Vec<String> {
    let mut names: Vec<String> = fs::read_dir(home)
        .map(|entries| {
            entries
                .flatten()
                .filter(|entry| entry.path().is_dir())
                .filter_map(|entry| {
                    let name = entry.file_name().to_string_lossy().to_string();
                    name.strip_suffix(".avd").map(str::to_string)
                })
                .collect()
        })
        .unwrap_or_default();
    crate::sortnatural::sort(&mut names);
    names
}

/// Rotation enum for the label the toolbar shows.
fn rotation_from_label(label: &str) -> crate::devicerotate::Rotation {
    use crate::devicerotate::Rotation;
    match label {
        "Landscape" => Rotation::Landscape,
        "ReversePortrait" => Rotation::ReversePortrait,
        "ReverseLandscape" => Rotation::ReverseLandscape,
        _ => Rotation::Portrait,
    }
}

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

/// TODO-style markers that appear inside a comment, listed by the TODO view.
pub const TODO_MARKERS: &[&str] = &["TODO", "FIXME", "HACK", "XXX"];

/// TODO-style markers that appear inside a comment, with their line numbers.
pub fn todo_items_in(path: &Path, text: &str) -> Vec<TodoItem> {
    let mut items = Vec::new();
    for (index, line) in text.lines().enumerate() {
        let upper = line.to_ascii_uppercase();
        let Some((byte_position, marker)) = TODO_MARKERS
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
            text: crate::utf8boundary::ellipsize(line.trim(), 120),
        });
    }
    items
}

/// Quote one value for a POSIX shell command line (adb shell runs one).
fn shell_quote(value: &str) -> String {
    crate::shquote::posix(value)
}

/// Collect `.xml` files under a test-results tree, depth- and count-capped.
fn collect_xml_reports(directory: &Path, depth: usize, out: &mut Vec<PathBuf>) {
    if depth > 8 || out.len() >= 200 {
        return;
    }
    let Ok(entries) = fs::read_dir(directory) else {
        return;
    };
    for entry in entries.flatten() {
        let path = entry.path();
        if path.is_dir() {
            collect_xml_reports(&path, depth + 1, out);
        } else if path.extension().and_then(|extension| extension.to_str()) == Some("xml") {
            out.push(path);
        }
    }
}

/// Run `command` in `directory` on a worker thread, then map its combined
/// output text through `parse`. Used by the Gradle task list and the git status
/// panel so the window never blocks on either tool.
fn spawn_output<T: Send + 'static>(
    directory: PathBuf,
    mut command: Command,
    parse: impl FnOnce(String) -> Result<T, String> + Send + 'static,
) -> Receiver<Result<T, String>> {
    // Background helpers must never flash a console window over the IDE (or
    // a game running next to it).
    #[cfg(windows)]
    {
        use std::os::windows::process::CommandExt;
        command.creation_flags(0x0800_0000); // CREATE_NO_WINDOW
    }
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
        studio.load_project(root);
        studio
    }

    /// Character span of `needle`, matching the editor's offset model.
    fn char_span(text: &str, needle: &str) -> (usize, usize) {
        let byte = text.find(needle).expect("needle in text");
        let start = text[..byte].chars().count();
        (start, start + needle.chars().count())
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
    fn workspace_edit_refusal_touches_nothing() {
        let root = scratch("workspace-edit");
        let open = root.join("Open.kt");
        let closed = root.join("Closed.kt");
        fs::write(&open, "class Open\n").unwrap();
        fs::write(&closed, "class Closed\n").unwrap();

        let mut studio = studio_for(&root);
        studio.request_file(&open);
        let insert = |line: usize, text: &str| crate::lsp::TextEdit {
            start_line: line,
            start_col: 0,
            end_line: line,
            end_col: 0,
            new_text: text.to_string(),
        };
        let edit = |changes: Vec<(PathBuf, Vec<crate::lsp::TextEdit>)>| crate::lsp::WorkspaceEdit {
            changes,
        };

        // One valid open-buffer edit followed by an impossible range: the
        // whole batch is refused before the buffer or the disk is touched.
        let bad = edit(vec![
            (open.clone(), vec![insert(0, "// ")]),
            (
                closed.clone(),
                vec![crate::lsp::TextEdit {
                    start_line: 1,
                    start_col: 0,
                    end_line: 0,
                    end_col: 0,
                    new_text: "x".to_string(),
                }],
            ),
        ]);
        assert!(studio.apply_workspace_edit(&bad).is_err());
        assert_eq!(studio.doc().unwrap().text, "class Open\n");
        assert_eq!(fs::read_to_string(&closed).unwrap(), "class Closed\n");

        // A target that is neither open nor on disk is refused the same way.
        let missing = edit(vec![
            (open.clone(), vec![insert(0, "// ")]),
            (root.join("Gone.kt"), vec![insert(0, "x")]),
        ]);
        assert!(studio.apply_workspace_edit(&missing).is_err());
        assert_eq!(studio.doc().unwrap().text, "class Open\n");

        // Every target resolves: the buffer becomes one undoable edit and the
        // closed file is written.
        let good = edit(vec![
            (open.clone(), vec![insert(0, "// ")]),
            (closed.clone(), vec![insert(0, "// ")]),
        ]);
        studio.apply_workspace_edit(&good).unwrap();
        assert_eq!(studio.doc().unwrap().text, "// class Open\n");
        assert_eq!(fs::read_to_string(&closed).unwrap(), "// class Closed\n");
        assert!(studio.doc_mut().unwrap().undo().is_some());
        assert_eq!(studio.doc().unwrap().text, "class Open\n");

        let _ = fs::remove_dir_all(&root);
    }

    #[test]
    fn document_versions_are_stable_and_monotonic() {
        let root = scratch("versions");
        let file = root.join("Versioned.kt");
        fs::write(&file, "val a = 1\n").unwrap();

        let mut studio = studio_for(&root);
        studio.request_file(&file);
        let id = studio.doc().unwrap().id;
        assert_eq!(studio.doc().unwrap().version, 0);

        // An edit through the command path is one new revision.
        {
            let doc = studio.doc_mut().unwrap();
            let old = doc.text.clone();
            let before = doc.caret_state();
            doc.text.push_str("val b = 2\n");
            let after = doc.caret_state();
            doc.record_command(&old, before, after);
        }
        assert_eq!(studio.doc().unwrap().version, 1);

        // Saving writes the bytes but does not change the revision.
        studio.doc_mut().unwrap().save().unwrap();
        assert_eq!(studio.doc().unwrap().version, 1);
        assert!(!studio.doc().unwrap().dirty());
        assert_eq!(studio.doc().unwrap().id, id);

        // An external change is refused, not silently overwritten.
        fs::write(&file, "val external = 3\n").unwrap();
        assert!(matches!(
            studio.doc_mut().unwrap().save(),
            Err(SaveError::Conflict)
        ));
        assert_eq!(studio.doc().unwrap().version, 1);

        // Reloading takes the disk text as the next revision, same id.
        studio.doc_mut().unwrap().reload_from_disk().unwrap();
        assert_eq!(studio.doc().unwrap().text, "val external = 3\n");
        assert_eq!(studio.doc().unwrap().version, 2);
        assert_eq!(studio.doc().unwrap().id, id);
        assert!(!studio.doc().unwrap().dirty());

        // Undo is a further revision, never a reuse of an old number.
        assert!(studio.doc_mut().unwrap().undo().is_some());
        assert_eq!(studio.doc().unwrap().version, 3);

        // A different buffer gets a different id.
        let other = root.join("Other.kt");
        fs::write(&other, "val c = 4\n").unwrap();
        studio.request_file(&other);
        assert_ne!(studio.doc().unwrap().id, id);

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

    /// One default run configuration for `root`, for run-path tests.
    fn app_config(root: &Path) -> RunConfig {
        RunConfig {
            label: "app · debug".into(),
            task: ":app:assembleDebug".into(),
            module: ":app".into(),
            variant: "debug".into(),
            module_dir: root.join("app"),
            application_id: "example.app".into(),
        }
    }

    #[test]
    fn rerun_repeats_the_recorded_task_and_module() {
        let root = scratch("rerun-record");
        let app_dir = root.join("app");
        let mut studio = studio_for(&root);
        studio.configs = vec![app_config(&root)];

        // The CLI does not exist, so the spawn fails, but the attempt is
        // recorded for Rerun.
        assert!(studio.run_active().is_err());
        let recorded = studio.last_run.clone().expect("the attempt is recorded");
        assert_eq!(recorded.task, ":app:assembleDebug");
        assert_eq!(recorded.module_dir.as_deref(), Some(app_dir.as_path()));

        // Changing the selection must not change what Rerun repeats.
        studio.configs[0].task = ":app:assembleRelease".into();
        studio.configs[0].module_dir = root.join("other");
        assert!(studio.rerun_last().is_err());
        let repeated = studio.last_run.as_ref().unwrap();
        assert_eq!(repeated.task, ":app:assembleDebug");
        assert_eq!(repeated.module_dir.as_deref(), Some(app_dir.as_path()));

        let _ = fs::remove_dir_all(&root);
    }

    #[test]
    fn rerun_without_a_record_is_refused() {
        let root = scratch("rerun-none");
        let mut studio = studio_for(&root);
        let error = studio.rerun_last().unwrap_err();
        assert!(error.contains("Nothing to rerun"), "{error}");
        let _ = fs::remove_dir_all(&root);
    }

    #[test]
    fn rerun_refuses_a_record_from_another_project() {
        let root = scratch("rerun-project");
        let other = scratch("rerun-other");
        let mut studio = studio_for(&root);
        studio.configs = vec![app_config(&root)];
        assert!(studio.run_active().is_err());
        studio.project = Some(other.clone());
        let error = studio.rerun_last().unwrap_err();
        assert!(error.contains("another project"), "{error}");
        let _ = fs::remove_dir_all(&root);
        let _ = fs::remove_dir_all(&other);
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
    fn breadcrumb_crumbs_target_each_prefix() {
        let root = scratch("breadcrumb-targets");
        let pkg = root.join("app").join("src");
        fs::create_dir_all(&pkg).unwrap();
        let file = pkg.join("Main.kt");
        fs::write(&file, "fun main() {}\n").unwrap();

        let mut studio = studio_for(&root);
        studio.request_file(&file);
        let crumbs = studio.breadcrumb_crumbs();
        let labels: Vec<&str> = crumbs.iter().map(|crumb| crumb.label.as_str()).collect();
        assert_eq!(labels, ["app", "src", "Main.kt"]);
        assert_eq!(
            crumbs[0].target,
            Some((root.join("app").display().to_string(), 1))
        );
        assert_eq!(crumbs[2].target, Some((file.display().to_string(), 1)));

        let _ = fs::remove_dir_all(&root);
    }

    #[test]
    fn jump_to_matching_bracket_moves_the_caret() {
        let root = scratch("bracket-jump");
        let file = root.join("a.kt");
        fs::write(&file, "fun f() { val x = (1 + 2) }\n").unwrap();
        let mut studio = studio_for(&root);
        studio.request_file(&file);
        let open = studio.doc().unwrap().text.rfind('(').unwrap();
        let close = open + 6;

        studio.doc_mut().unwrap().set_caret(open, open);
        studio.jump_to_matching_bracket();
        assert_eq!(studio.doc().unwrap().caret, close);

        // Just after a closing bracket, the search looks one character back.
        studio.doc_mut().unwrap().set_caret(close, close);
        studio.jump_to_matching_bracket();
        assert_eq!(studio.doc().unwrap().caret, open);

        let _ = fs::remove_dir_all(&root);
    }

    #[test]
    fn live_template_tab_fills_mirrors_and_ends() {
        let root = scratch("live-template-tab");
        let file = root.join("a.kt");
        fs::write(&file, "").unwrap();
        let mut studio = studio_for(&root);
        studio.request_file(&file);

        // `tryc` repeats $EXCEPTION$ as a mirror.
        studio.insert_live_template(9);
        assert!(studio.live_template.is_some());

        let replace_first = |studio: &mut Studio, value: &str| {
            let text = studio.doc().unwrap().text.clone();
            let slot = crate::livetemplates::placeholders(&text)
                .into_iter()
                .find(|slot| !slot.mirror)
                .unwrap();
            let new: String = text
                .chars()
                .take(slot.start)
                .chain(value.chars())
                .chain(text.chars().skip(slot.end))
                .collect();
            studio.doc_mut().unwrap().text = new;
        };

        replace_first(&mut studio, "e");
        assert!(studio.live_template_tab(false));
        let mid = studio.doc().unwrap().text.clone();
        assert!(mid.contains("catch (e: $TYPE$)"), "{mid}");
        assert!(mid.contains("e.printStackTrace()"), "{mid}");

        replace_first(&mut studio, "Exception");
        assert!(studio.live_template_tab(false));

        assert!(studio.live_template.is_none());
        assert_eq!(
            studio.doc().unwrap().text,
            "try {\n    \n} catch (e: Exception) {\n    e.printStackTrace()\n}"
        );

        let _ = fs::remove_dir_all(&root);
    }

    #[test]
    fn escape_finishes_a_live_template_session() {
        let root = scratch("live-template-escape");
        let file = root.join("a.kt");
        fs::write(&file, "").unwrap();
        let mut studio = studio_for(&root);
        studio.request_file(&file);
        studio.insert_live_template(1);
        assert!(studio.live_template.is_some());
        studio.finish_live_template();
        assert!(studio.live_template.is_none());

        let _ = fs::remove_dir_all(&root);
    }

    #[test]
    fn refresh_highlight_tracks_edits_and_reuses_the_cache() {
        let root = scratch("highlight-incremental");
        let file = root.join("Big.kt");
        let text: String = (0..300).map(|i| format!("val v{i} = {i} // note\n")).collect();
        fs::write(&file, &text).unwrap();
        let mut studio = studio_for(&root);
        studio.request_file(&file);

        studio.refresh_highlight();
        let first = studio.highlight_tokens.clone();
        assert!(!first.is_empty());

        // No text change: the cached Arc is kept, nothing is re-tokenised.
        studio.refresh_highlight();
        assert!(std::sync::Arc::ptr_eq(&first, &studio.highlight_tokens));

        // One edited line: the result still equals a full tokenisation.
        let edited = text.replacen("val v3 = 3", "val v3 = 300", 1);
        studio.doc_mut().unwrap().text = edited.clone();
        studio.refresh_highlight();
        assert_eq!(
            *studio.highlight_tokens,
            crate::highlight::tokens_for_lines(&edited, 1, edited.split('\n').count())
        );

        let _ = fs::remove_dir_all(&root);
    }

    #[test]
    fn format_java_selection_leaves_other_lines_untouched() {
        let root = scratch("java-format");
        let file = root.join("A.java");
        let text = "class A {\nvoid f() {\nint x = 1;\n}\nvoid g() {  }\n}\n";
        fs::write(&file, text).unwrap();
        let mut studio = studio_for(&root);
        studio.request_file(&file);
        let start = text.find("void f").unwrap();
        let end = text.find("void g").unwrap();
        // Offsets are chars; this ASCII text makes bytes == chars.
        studio.doc_mut().unwrap().set_caret(end, start);

        studio.lsp_format_active().unwrap();

        let out = studio.doc().unwrap().text.clone();
        assert!(out.starts_with("class A {\n"), "{out}");
        assert!(out.ends_with("void g() {  }\n}\n"), "{out}");
        assert!(out.contains("    void f() {\n        int x = 1;\n    }\n"), "{out}");

        let _ = fs::remove_dir_all(&root);
    }

    #[test]
    fn format_java_whole_document_reindents() {
        let root = scratch("java-format-all");
        let file = root.join("B.java");
        fs::write(&file, "class B {\nvoid f() {\nint y = 2;\n}\n}\n").unwrap();
        let mut studio = studio_for(&root);
        studio.request_file(&file);

        studio.lsp_format_active().unwrap();

        assert_eq!(
            studio.doc().unwrap().text,
            "class B {\n    void f() {\n        int y = 2;\n    }\n}\n"
        );
        let _ = fs::remove_dir_all(&root);
    }

    #[test]
    fn format_kotlin_selection_without_lsp_uses_local_formatter() {
        let root = scratch("kotlin-format");
        let file = root.join("A.kt");
        let text = "fun f() {\nval x = 1\n}\nfun g() {  }\n";
        fs::write(&file, text).unwrap();
        let mut studio = studio_for(&root);
        studio.request_file(&file);
        let start = text.find("val x").unwrap();
        let end = text.find("fun g").unwrap();
        // Offsets are chars; this ASCII text makes bytes == chars.
        studio.doc_mut().unwrap().set_caret(end, start);

        studio.lsp_format_active().unwrap();

        let out = studio.doc().unwrap().text.clone();
        assert!(out.starts_with("fun f() {\n"), "{out}");
        assert!(out.ends_with("fun g() {  }\n"), "{out}");
        assert!(out.contains("    val x = 1\n"), "{out}");

        let _ = fs::remove_dir_all(&root);
    }

    #[test]
    fn type_hierarchy_lists_supertypes_and_subtypes() {
        let root = scratch("type-hierarchy");
        let file = root.join("Shape.kt");
        fs::write(&file, "interface Shape\nopen class Base : Shape\nclass Circle : Base\n")
            .unwrap();
        let mut studio = studio_for(&root);
        studio.request_file(&file);
        let offset = studio.doc().unwrap().text.find("Circle").unwrap();
        studio.doc_mut().unwrap().set_caret(offset + 2, offset + 2);

        studio.open_type_hierarchy();

        assert!(studio.type_hierarchy_open);
        assert_eq!(studio.type_hierarchy_name, "Circle");
        let names: Vec<&str> = studio
            .type_hierarchy_nodes
            .iter()
            .map(|node| node.name.as_str())
            .collect();
        assert!(names.contains(&"Base"), "{names:?}");
        assert!(names.contains(&"Shape"), "{names:?}");

        let index = studio
            .type_hierarchy_nodes
            .iter()
            .position(|node| node.name == "Shape")
            .unwrap();
        studio.open_type_hierarchy_node(index);
        assert_eq!(studio.doc().unwrap().path, file);

        let _ = fs::remove_dir_all(&root);
    }

    #[test]
    fn call_hierarchy_lists_callers_and_callees() {
        let root = scratch("call-hierarchy");
        let file = root.join("Flow.kt");
        fs::write(
            &file,
            "fun start() {\n    middle()\n}\n\nfun middle() {\n    end()\n}\n\nfun end() {\n}\n",
        )
        .unwrap();
        let mut studio = studio_for(&root);
        studio.request_file(&file);
        let offset = studio.doc().unwrap().text.find("middle").unwrap();
        studio.doc_mut().unwrap().set_caret(offset + 2, offset + 2);

        studio.open_call_hierarchy();

        assert!(studio.call_hierarchy_open);
        assert_eq!(studio.call_hierarchy_name, "middle");
        assert!(studio.call_hierarchy_show_callers);
        let names: Vec<&str> = studio
            .call_hierarchy_nodes
            .iter()
            .map(|node| node.name.as_str())
            .collect();
        assert!(names.contains(&"start"), "{names:?}");

        studio.toggle_call_hierarchy_direction();
        let names: Vec<&str> = studio
            .call_hierarchy_nodes
            .iter()
            .map(|node| node.name.as_str())
            .collect();
        assert!(names.contains(&"end"), "{names:?}");

        let index = studio
            .call_hierarchy_nodes
            .iter()
            .position(|node| node.name == "end")
            .unwrap();
        studio.open_call_hierarchy_node(index);
        assert_eq!(studio.doc().unwrap().path, file);

        let _ = fs::remove_dir_all(&root);
    }

    #[test]
    fn go_to_implementation_picks_the_matching_overload() {
        let root = scratch("goto-impl");
        let api = root.join("Runner.kt");
        fs::write(
            &api,
            "interface Runner {\n    fun run(count: Int)\n    fun run(label: String)\n}\n",
        )
        .unwrap();
        let fast = root.join("FastRunner.kt");
        fs::write(
            &fast,
            "class FastRunner : Runner {\n    override fun run(count: Int) {}\n    override fun run(label: String) {}\n}\n",
        )
        .unwrap();
        let unrelated = root.join("Unrelated.kt");
        fs::write(
            &unrelated,
            "class Unrelated {\n    fun run(count: Int) {}\n}\n",
        )
        .unwrap();

        let mut studio = studio_for(&root);
        studio.request_file(&api);
        studio.cursor = (2, 9); // on `run` of the Int overload

        studio.goto_implementation_at_caret();

        // Exactly one override matches, so it opens directly - the other
        // overload and the unrelated same-named method are not offered.
        assert!(
            !studio.impl_open,
            "ambiguous chooser should not open: {:?}",
            studio.impl_sites
        );
        assert_eq!(studio.doc().unwrap().path, fast);

        let _ = fs::remove_dir_all(&root);
    }

    #[test]
    fn project_intelligence_groups_and_filters() {
        let root = scratch("project-intel");
        let app = root.join("app/src/main/java/dev/rstudio");
        fs::create_dir_all(&app).unwrap();
        fs::write(root.join("app/build.gradle.kts"), "android {}\n").unwrap();
        fs::write(
            app.join("MainActivity.kt"),
            "class MainActivity {\n    @Composable\n    fun Home() {}\n}\n",
        )
        .unwrap();
        fs::create_dir_all(root.join("app/src/main/res/layout")).unwrap();
        fs::write(
            root.join("app/src/main/res/layout/activity_main.xml"),
            "<LinearLayout />\n",
        )
        .unwrap();

        let mut studio = studio_for(&root);
        studio.open_project_intelligence();
        assert!(studio.project_intel_open);

        let groups: Vec<crate::projectintel::Group> = studio
            .project_intel_groups()
            .iter()
            .map(|(group, _)| *group)
            .collect();
        use crate::projectintel::Group;
        for expected in [Group::Module, Group::Activity, Group::Compose, Group::Resource] {
            assert!(groups.contains(&expected), "missing {expected:?} in {groups:?}");
        }

        studio.project_intel_query = "activity_main".to_string();
        let flat = studio.project_intel_flat();
        assert_eq!(flat.len(), 1);
        assert_eq!(studio.project_intel_items[flat[0]].group, Group::Resource);

        // Collapsing a group hides its rows from the flat order.
        studio.project_intel_query.clear();
        let before = studio.project_intel_flat().len();
        studio.toggle_project_intel_group(Group::Activity);
        let after = studio.project_intel_flat().len();
        assert!(after < before);

        let _ = fs::remove_dir_all(&root);
    }

    #[test]
    fn change_impact_finds_dependents_and_jumps() {
        let root = scratch("change-impact");
        fs::create_dir_all(root.join("app")).unwrap();
        fs::write(root.join("app/build.gradle.kts"), "android {}\n").unwrap();
        let model = root.join("app/src/main/java/dev/rstudio/model");
        let ui = root.join("app/src/main/java/dev/rstudio/ui");
        let test = root.join("app/src/test/java/dev/rstudio");
        fs::create_dir_all(&model).unwrap();
        fs::create_dir_all(&ui).unwrap();
        fs::create_dir_all(&test).unwrap();
        let user = model.join("User.kt");
        fs::write(&user, "class User(val name: String)\n").unwrap();
        let profile = ui.join("Profile.kt");
        fs::write(&profile, "fun show(user: User) {}\n").unwrap();
        let user_test = test.join("UserTest.kt");
        fs::write(&user_test, "class UserTest { fun renders() { User(\"a\") } }\n").unwrap();

        let mut studio = studio_for(&root);
        studio.request_file(&user);
        studio.doc_mut().unwrap().set_caret(6, 6); // inside `User`

        studio.open_change_impact();

        assert!(studio.impact_open);
        let impact = studio.impact.clone().unwrap();
        assert_eq!(impact.symbol, "User");
        assert_eq!(impact.modules, vec!["app".to_string()]);
        assert!(impact.tests.iter().any(|path| path.ends_with("UserTest.kt")));
        let index = impact
            .references
            .iter()
            .position(|reference| reference.path.ends_with("Profile.kt"))
            .unwrap();

        studio.open_impact_reference(index);
        assert!(studio.doc().unwrap().path.ends_with("Profile.kt"));

        let _ = fs::remove_dir_all(&root);
    }

    #[test]
    fn replace_in_files_previews_and_applies_only_checked_rows() {
        let root = scratch("replace-in-files");
        let open_file = root.join("Open.kt");
        fs::write(&open_file, "val target = 1\nval other = 2\n").unwrap();
        let closed = root.join("Closed.kt");
        fs::write(&closed, "// target here\n").unwrap();
        let mut studio = studio_for(&root);
        studio.request_file(&open_file);

        studio.find_in_files.query = "target".to_string();
        studio.find_in_files.replace_with = "renamed".to_string();
        studio.find_in_files.results = vec![
            crate::findinfiles::FileMatches {
                path: open_file.clone(),
                relative: "Open.kt".to_string(),
                matches: Vec::new(),
            },
            crate::findinfiles::FileMatches {
                path: closed.clone(),
                relative: "Closed.kt".to_string(),
                matches: Vec::new(),
            },
        ];
        studio.preview_replace_in_files();
        assert_eq!(studio.find_in_files.replace_preview.len(), 2);
        assert_eq!(studio.find_in_files_checked, vec![true, true]);

        // Uncheck the closed file's only changed line.
        studio.find_in_files_checked[1] = false;
        let (files, count) = studio.apply_checked_replace_in_files().unwrap();
        assert_eq!((files, count), (1, 1));
        // The open file became an undoable editor edit; the unchecked file is
        // untouched on disk.
        assert_eq!(
            studio.doc().unwrap().text,
            "val renamed = 1\nval other = 2\n"
        );
        assert_eq!(fs::read_to_string(&closed).unwrap(), "// target here\n");

        let _ = fs::remove_dir_all(&root);
    }

    #[test]
    fn find_usages_locally_excludes_same_named_symbols_in_other_scopes() {
        let root = scratch("find-usages-scope");
        let a = root.join("a");
        let b = root.join("b");
        fs::create_dir_all(&a).unwrap();
        fs::create_dir_all(&b).unwrap();
        let parser_a = a.join("Parser.kt");
        fs::write(
            &parser_a,
            "package a\nclass Parser {\n    fun taste() {}\n    fun again() { taste() }\n}\n",
        )
        .unwrap();
        fs::write(
            b.join("Parser.kt"),
            "package b\nclass Parser {\n    fun taste() {}\n    fun again() { taste() }\n}\n",
        )
        .unwrap();

        let mut studio = studio_for(&root);
        studio.request_file(&parser_a);
        studio.cursor = (3, 9); // on the `taste` declaration
        studio.lsp_find_usages_at_caret().unwrap();

        assert!(studio.references_open);
        let lines: Vec<usize> = studio.references.iter().map(|location| location.line + 1).collect();
        // The declaration and the nested call are kept...
        assert_eq!(lines, vec![3, 4]);
        // ...and only from the a package.
        assert!(studio
            .references
            .iter()
            .all(|location| location.path == parser_a));

        let _ = fs::remove_dir_all(&root);
    }

    #[test]
    fn safe_delete_refuses_symbol_used_in_another_file() {
        let root = scratch("safe-delete-used");
        let main = root.join("Main.kt");
        fs::write(&main, "class Target\n").unwrap();
        fs::write(root.join("Use.kt"), "fun use() = Target()\n").unwrap();

        let mut studio = studio_for(&root);
        studio.request_file(&main);
        studio.cursor = (1, 7);
        studio.safe_delete_at_caret().unwrap();

        assert!(studio.safe_delete_open);
        assert_eq!(studio.doc().unwrap().text, "class Target\n");
        let scan = studio.safe_delete_scan.as_ref().unwrap();
        assert_eq!(scan.verdict(), crate::safedelete::DeleteVerdict::Used);
        assert!(!scan.allows_delete(true));

        let _ = fs::remove_dir_all(&root);
    }

    #[test]
    fn safe_delete_refuses_incomplete_scan_and_allows_force() {
        let root = scratch("safe-delete-incomplete");
        let main = root.join("Main.kt");
        fs::write(&main, "class Target\n").unwrap();
        fs::write(root.join("Broken.kt"), [0xFFu8, 0xFE, 0x00]).unwrap();
        fs::write(
            root.join("Big.kt"),
            " ".repeat(crate::safedelete::MAX_SCAN_BYTES + 1),
        )
        .unwrap();

        let mut studio = studio_for(&root);
        studio.request_file(&main);
        studio.cursor = (1, 7);
        studio.safe_delete_at_caret().unwrap();

        assert!(studio.safe_delete_open);
        let scan = studio.safe_delete_scan.clone().unwrap();
        assert_eq!(scan.verdict(), crate::safedelete::DeleteVerdict::Uncertain);
        assert!(!scan.allows_delete(false));
        assert!(scan.allows_delete(true));
        let summary = scan.summary();
        assert!(summary.contains("Broken.kt"), "{summary}");
        assert!(summary.contains("Big.kt"), "{summary}");

        studio.safe_delete_force().unwrap();
        assert!(!studio.safe_delete_open);
        assert_eq!(studio.doc().unwrap().text, "");

        let _ = fs::remove_dir_all(&root);
    }

    #[test]
    fn safe_delete_deletes_clean_declaration() {
        let root = scratch("safe-delete-clean");
        let main = root.join("Main.kt");
        fs::write(&main, "class Target {\n}\nval after = 1\n").unwrap();

        let mut studio = studio_for(&root);
        studio.request_file(&main);
        studio.cursor = (1, 7);
        studio.safe_delete_at_caret().unwrap();

        assert!(!studio.safe_delete_open);
        assert_eq!(studio.doc().unwrap().text, "val after = 1\n");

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
    fn todo_markers_are_listed_and_all_recognised() {
        assert_eq!(TODO_MARKERS, &["TODO", "FIXME", "HACK", "XXX"]);
        let text: String = TODO_MARKERS
            .iter()
            .map(|marker| format!("// {marker}: thing\n"))
            .collect();
        let items = todo_items_in(Path::new("a.kt"), &text);
        let markers: Vec<&str> = items.iter().map(|item| item.marker.as_str()).collect();
        assert_eq!(markers, TODO_MARKERS);
    }

    #[test]
    fn todo_scan_does_not_depend_on_the_display_tree() {
        let root = scratch("todo-walk");
        fs::write(root.join("a.kt"), "// TODO: first\n").unwrap();
        fs::write(root.join("b.kt"), "// FIXME: later\n").unwrap();
        let mut studio = studio_for(&root);
        // The display tree can be truncated; the scan reads the project itself.
        studio.tree.clear();
        studio.scan_todos();
        let markers: Vec<&str> = studio
            .todos
            .iter()
            .map(|item| item.marker.as_str())
            .collect();
        assert_eq!(markers, vec!["TODO", "FIXME"]);
        let _ = fs::remove_dir_all(&root);
    }

    #[test]
    fn local_history_restores_a_previous_revision_before_any_commit() {
        let root = scratch("local-history");
        let file = root.join("Notes.kt");
        fs::write(&file, "val first = 1\n").unwrap();
        let mut studio = studio_for(&root);
        let store = scratch("local-history-store");
        studio.local_history_root = Some(store.clone());
        studio.open_tab(&file);

        // Two saves make two stored revisions - no Git involved.
        studio.doc_mut().unwrap().text = "val second = 2\n".to_string();
        studio.save_active().unwrap();
        studio.doc_mut().unwrap().text = "val third = 3\n".to_string();
        studio.save_active().unwrap();

        studio.open_local_history();
        assert!(studio.local_history_open);
        let index = studio
            .local_history
            .iter()
            .position(|entry| fs::read_to_string(&entry.path).unwrap() == "val second = 2\n")
            .expect("the second revision is stored");
        studio.restore_history(index).unwrap();
        assert_eq!(studio.doc().unwrap().text, "val second = 2\n");
        assert!(!studio.local_history_open);
        // The restore is one undo step back to the newest revision.
        assert!(studio.undo());
        assert_eq!(studio.doc().unwrap().text, "val third = 3\n");

        let _ = fs::remove_dir_all(&root);
        let _ = fs::remove_dir_all(&store);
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

    /// RS-053: the recent-files switcher lists newest first, filters by a
    /// partial name and opens the chosen file.
    #[test]
    fn recent_files_switch_to_a_recently_used_file() {
        let root = scratch("recent-files");
        let a = root.join("Alpha.kt");
        let b = root.join("Beta.kt");
        fs::write(&a, "a").unwrap();
        fs::write(&b, "b").unwrap();

        let mut studio = studio_for(&root);
        studio.request_file(&a);
        studio.request_file(&b);
        assert_eq!(studio.recent_files.first(), Some(&b), "newest first");

        studio.open_recent_files();
        studio.recent_files_query = "alpha".to_string();
        assert_eq!(studio.recent_file_candidates(), vec![a.clone()]);
        studio.open_recent_file(&a);
        assert!(!studio.recent_files_open);
        assert_eq!(studio.doc().unwrap().path, a);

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

    /// RS-432: a mixed-case selection becomes uppercase and the adjacent
    /// word is untouched.
    #[test]
    fn toggle_case_uppercases_a_mixed_selection() {
        let root = scratch("toggle-case");
        let file = root.join("a.kt");
        fs::write(&file, "HelloWorld adjacent\n").unwrap();
        let mut studio = studio_for(&root);
        studio.request_file(&file);
        studio.doc_mut().unwrap().set_caret(10, 0);
        studio.toggle_case_selection();
        assert_eq!(studio.doc().unwrap().text, "HELLOWORLD adjacent\n");
        let _ = fs::remove_dir_all(&root);
    }

    /// RS-050: `line:column` must apply both coordinates, clamped safely.
    #[test]
    fn goto_line_column_lands_on_the_column() {
        let root = scratch("goto-column");
        let file = root.join("a.kt");
        fs::write(&file, "fun a() {}\nval x = 1\nval y = 2\n").unwrap();

        let mut studio = studio_for(&root);
        studio.request_file(&file);
        studio.goto_line_query = "2:5".to_string();
        studio.apply_goto_line().unwrap();
        assert_eq!(studio.cursor, (2, 5));

        studio.goto_line_query = "99:99".to_string();
        studio.apply_goto_line().unwrap();
        assert_eq!(studio.cursor.0, 3, "line clamps to the document");
        assert_eq!(studio.cursor.1, 10, "column clamps to line end + 1");

        let _ = fs::remove_dir_all(&root);
    }

    /// RS-050: the Go to File `:line:column` suffix must move the caret to
    /// the column too, not just the line.
    #[test]
    fn goto_file_query_lands_on_the_column() {
        let root = scratch("goto-file-column");
        let text = "fun a() {}\nval x = 1\n";
        let file = root.join("A.kt");
        fs::write(&file, text).unwrap();

        let mut studio = studio_for(&root);
        studio.goto_file_query = "A.kt:2:5".to_string();
        studio.open_goto_query(&file);
        assert_eq!(studio.cursor, (2, 5));
        assert_eq!(studio.doc().unwrap().caret, offset_of(text, 2, 5));

        // A column past the line end clamps instead of overshooting.
        studio.goto_file_query = "A.kt:2:99".to_string();
        studio.open_goto_query(&file);
        assert_eq!(studio.cursor, (2, 10));

        let _ = fs::remove_dir_all(&root);
    }

    /// RS-031: commenting a two-line selection touches every line and is one
    /// undo step.
    #[test]
    fn multiline_comment_touches_every_line() {
        let root = scratch("comment-lines");
        let file = root.join("a.kt");
        fs::write(&file, "val a = 1\nval b = 2\nval c = 3\n").unwrap();

        let mut studio = studio_for(&root);
        studio.request_file(&file);
        studio.doc_mut().unwrap().set_caret(13, 0);
        studio.toggle_comment();
        assert_eq!(
            studio.doc().unwrap().text,
            "// val a = 1\n// val b = 2\nval c = 3\n"
        );
        assert!(studio.undo());
        assert_eq!(
            studio.doc().unwrap().text,
            "val a = 1\nval b = 2\nval c = 3\n"
        );
        let _ = fs::remove_dir_all(&root);
    }

    /// RS-69: Inline Variable explains a shadowed name and a duplicated
    /// side-effecting initializer instead of rewriting either, and the
    /// buffer stays untouched.
    #[test]
    fn inline_var_refuses_shadowing_and_duplicated_side_effects() {
        let root = scratch("inline-var-refuse");
        let shadowed =
            "fun demo() {\n    val x = 1\n    println(x)\n    val x = 2\n    println(x)\n}\n";
        let shadowed_file = root.join("Shadow.kt");
        fs::write(&shadowed_file, shadowed).unwrap();
        let mut studio = studio_for(&root);
        studio.request_file(&shadowed_file);
        studio.inline_var_name = "x".to_string();
        let error = studio.apply_inline_var().unwrap_err();
        assert!(error.contains("shadowed"), "unexpected error: {error}");
        assert_eq!(studio.doc().unwrap().text, shadowed);

        let effectful = "fun demo() {\n    val x = next()\n    println(x)\n    println(x)\n}\n";
        let effectful_file = root.join("Effect.kt");
        fs::write(&effectful_file, effectful).unwrap();
        studio.request_file(&effectful_file);
        studio.inline_var_name = "x".to_string();
        let error = studio.apply_inline_var().unwrap_err();
        assert!(error.contains("side effects"), "unexpected error: {error}");
        assert_eq!(studio.doc().unwrap().text, effectful);
        let _ = fs::remove_dir_all(&root);
    }

    /// RS-69: a safe inline rewrites the use, closes the dialog and reports
    /// the result in the banner.
    #[test]
    fn inline_var_rewrites_a_safe_single_use() {
        let root = scratch("inline-var-apply");
        let file = root.join("Main.kt");
        fs::write(
            &file,
            "fun main() {\n    val answer = 42\n    println(answer)\n}\n",
        )
        .unwrap();
        let mut studio = studio_for(&root);
        studio.request_file(&file);
        studio.inline_var_name = "answer".to_string();
        studio.inline_var_open = true;

        studio.apply_inline_var().unwrap();

        assert_eq!(
            studio.doc().unwrap().text,
            "fun main() {\n    println(42)\n}\n"
        );
        assert!(!studio.inline_var_open, "the dialog closes after success");
        assert!(matches!(studio.banner, Some(Banner::Info(_))));
        let _ = fs::remove_dir_all(&root);
    }

    /// RS-064: without semantic resolution a rename must refuse when the
    /// symbol appears in unopened files instead of rewriting them blindly.
    #[test]
    fn rename_refuses_unopened_files() {
        let root = scratch("rename-refuse");
        let open = root.join("Open.kt");
        let other = root.join("Other.kt");
        let text = "class Apple { fun taste() = 1 }\n";
        fs::write(&open, text).unwrap();
        fs::write(&other, "class Banana { fun taste() = 2 }\n").unwrap();

        let mut studio = studio_for(&root);
        studio.request_file(&open);
        let offset = text.find("taste").unwrap();
        studio.doc_mut().unwrap().set_caret(offset, offset);
        studio.cursor = line_col_at(text, offset);
        let result = studio.rename_across_project("flavor");
        assert!(result.is_err(), "unopened files must block a lexical rename");
        assert_eq!(
            studio.doc().unwrap().text,
            text,
            "nothing is edited when the rename is refused"
        );
        assert_eq!(
            fs::read_to_string(&other).unwrap(),
            "class Banana { fun taste() = 2 }\n"
        );
        let _ = fs::remove_dir_all(&root);
    }

    /// SEMLOCK (A3.001): with no language server there is no reliable symbol
    /// identity, so even a fully-open same-named pair must not be renamed.
    #[test]
    fn rename_refuses_without_a_language_server() {
        let root = scratch("rename-semlock");
        let text = "class Apple { fun taste() = 1 }\n";
        let open = root.join("Apple.kt");
        let other = root.join("Banana.kt");
        fs::write(&open, text).unwrap();
        fs::write(&other, "class Banana { fun taste() = 2 }\n").unwrap();

        let mut studio = studio_for(&root);
        studio.request_file(&other);
        studio.request_file(&open);
        let offset = text.find("taste").unwrap();
        studio.doc_mut().unwrap().set_caret(offset, offset);
        studio.cursor = line_col_at(text, offset);
        studio.rename_query = "flavor".to_string();
        let result = studio.apply_rename();
        assert!(result.is_err(), "no language server means no rename");
        assert_eq!(studio.doc().unwrap().text, text);
        assert_eq!(
            fs::read_to_string(&other).unwrap(),
            "class Banana { fun taste() = 2 }\n"
        );
        let _ = fs::remove_dir_all(&root);
    }

    /// SEMLOCK (A3.001): an open class must not be saved and moved on disk by
    /// the name-only planner when no language server can resolve it.
    #[test]
    fn move_class_refuses_an_open_class_without_a_language_server() {
        let root = scratch("move-semlock");
        let package = root.join("app/src/main/java/com/example");
        fs::create_dir_all(&package).unwrap();
        let file = package.join("Foo.kt");
        fs::write(&file, "package com.example\n\nclass Foo\n").unwrap();

        let mut studio = studio_for(&root);
        studio.request_file(&file);
        studio.doc_mut().unwrap().text.push_str("// unsaved\n");
        studio.move_class_type = "Foo".to_string();
        studio.move_class_target = "com.demo".to_string();
        studio.preview_move_class();
        assert!(studio.move_class_plan.is_some(), "the plan itself is known");
        let result = studio.apply_move_class();
        assert!(result.is_err(), "no language server means no move");
        assert!(file.exists(), "the open class stays at its path");
        assert!(
            studio.doc().unwrap().text.contains("// unsaved"),
            "the open buffer keeps its unsaved edit"
        );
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
    fn search_index_discloses_excluded_files() {
        let root = scratch("search-index");
        fs::write(root.join("Ok.kt"), "class Ok\n").unwrap();
        fs::write(root.join("Binary.kt"), [0xFFu8, 0xFE, 0x00]).unwrap();
        let mut studio = studio_for(&root);
        studio.refresh_search_index();
        assert!(studio.search_symbols().iter().any(|(name, _)| name == "Ok"));
        match studio.banner.as_ref() {
            Some(Banner::Info(message)) => {
                assert!(message.contains("1 file(s) excluded"), "{message}");
            }
            other => panic!("exclusions were not disclosed: {other:?}"),
        }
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
    fn go_to_file_uses_fuzzy_matching() {
        let root = scratch("fuzzy");
        fs::write(root.join("MainActivity.kt"), "").unwrap();
        fs::write(root.join("other.txt"), "").unwrap();

        let studio = studio_for(&root);
        // "mact" is a subsequence of MainActivity, not a substring.
        let hits = studio.file_candidates("mact");
        assert_eq!(
            hits.first().map(|(_, name)| name.as_str()),
            Some("MainActivity.kt")
        );

        let _ = fs::remove_dir_all(&root);
    }

    #[test]
    fn binary_files_open_in_the_hex_view() {
        let root = scratch("hexview");
        let file = root.join("image.bin");
        fs::write(&file, [0u8, 1, 2, 0xFF, 0x41]).unwrap();

        let mut studio = studio_for(&root);
        studio.request_file(&file);
        assert!(studio.tabs.is_empty(), "binary file entered the text editor");
        let (path, text) = studio.hex_view.clone().unwrap();
        assert_eq!(path, file);
        assert!(text.contains("41"));

        let _ = fs::remove_dir_all(&root);
    }

    #[test]
    fn indent_conversion_runs_through_line_operations() {
        let root = scratch("indent");
        let file = root.join("a.txt");
        fs::write(&file, "\tif (x) {\n\t\treturn;\n\t}\n").unwrap();

        let mut studio = studio_for(&root);
        studio.request_file(&file);
        studio.apply_line_operation(LineOperation::TabsToSpaces);
        assert_eq!(
            studio.doc().unwrap().text,
            "    if (x) {\n        return;\n    }\n"
        );
        studio.apply_line_operation(LineOperation::SpacesToTabs);
        assert_eq!(studio.doc().unwrap().text, "\tif (x) {\n\t\treturn;\n\t}\n");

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

    /// RS-122: selecting in the tree/canvas focuses the same XML range in the
    /// code editor, and an out-of-range index clears the inspector.
    #[test]
    fn select_layout_element_focuses_the_xml_range() {
        let root = scratch("layoutselect");
        let file = root.join("activity_main.xml");
        let xml = "<LinearLayout android:orientation=\"vertical\">\n  <Button android:text=\"A\" />\n  <Button android:text=\"B\" />\n</LinearLayout>\n";
        fs::write(&file, xml).unwrap();

        let mut studio = studio_for(&root);
        studio.request_file(&file);
        studio.refresh_layout_elements();
        studio.select_layout_element(2);
        let (start, end) = char_span(xml, "<Button android:text=\"B\" />");
        let doc = studio.doc().unwrap();
        assert_eq!(doc.anchor, start, "anchor at the element start");
        assert_eq!(doc.caret, end, "caret at the element end");
        assert_eq!(studio.layout_attr_text, "B");

        // An index past the list selects nothing and clears the inspector.
        studio.select_layout_element(99);
        assert!(studio.layout_editor.selected().is_none());
        assert!(studio.layout_attr_text.is_empty());

        let _ = fs::remove_dir_all(&root);
    }

    /// RS-122: the palette places the widget under the selected parent with a
    /// canvas rectangle persisted into the XML, and one undo removes it.
    #[test]
    fn insert_widget_places_under_the_selected_parent_with_a_placement() {
        let root = scratch("insert-widget");
        let file = root.join("activity_main.xml");
        let xml = "<LinearLayout android:orientation=\"vertical\">\n    <Button />\n</LinearLayout>\n";
        fs::write(&file, xml).unwrap();

        let mut studio = studio_for(&root);
        studio.request_file(&file);
        studio.refresh_layout_elements();
        studio.select_layout_element(0); // the LinearLayout is the parent

        studio.insert_widget("TextView").unwrap();

        let text = studio.doc().unwrap().text.clone();
        let widget = text.find("<TextView").expect("widget inserted");
        let button = text.find("<Button").expect("existing child kept");
        let close = text.find("</LinearLayout>").expect("root close kept");
        assert!(widget > button && widget < close, "last child: {text}");
        assert!(text.contains("android:id=\"@+id/text_view\""), "{text}");

        // The selected element is the new widget and its rectangle loads back.
        let start = studio.layout_editor.selected().expect("new widget selected").start;
        assert_eq!(start, widget);
        let placement = crate::layout_editor::load(&text, start).expect("placement persisted");
        assert_eq!(placement.element, start);
        assert_eq!((placement.x, placement.y), (0.0, 0.0));
        assert_eq!((placement.width, placement.height), (120.0, 48.0));

        // One undo step restores the original document.
        studio.undo();
        assert_eq!(studio.doc().unwrap().text, xml);
        let _ = fs::remove_dir_all(&root);
    }

    /// RS-129: a guideline is inserted through the guidelines module with the
    /// document's own line ending, parsed into the model, and undone in one step.
    #[test]
    fn add_guideline_inserts_through_the_module_and_parses_it() {
        let root = scratch("guideline");
        let file = root.join("activity_main.xml");
        let xml = "<androidx.constraintlayout.widget.ConstraintLayout>\r\n</androidx.constraintlayout.widget.ConstraintLayout>\r\n";
        fs::write(&file, xml).unwrap();

        let mut studio = studio_for(&root);
        studio.request_file(&file);
        studio.guideline_id = "guide".to_string();
        studio.guideline_orientation = "vertical".to_string();
        studio.guideline_position = "50%".to_string();

        studio.add_guideline().unwrap();

        let text = studio.doc().unwrap().text.clone();
        assert!(
            text.contains("androidx.constraintlayout.widget.Guideline"),
            "{text}"
        );
        assert!(
            text.contains("app:layout_constraintGuide_percent=\"0.5\""),
            "{text}"
        );
        assert!(
            text.matches("\r\n").count() > xml.matches("\r\n").count(),
            "document line ending kept: {text:?}"
        );
        assert_eq!(studio.guidelines.len(), 1);
        assert_eq!(studio.guidelines[0].id, "guide");
        assert_eq!(studio.guidelines[0].position, "50%");

        studio.undo();
        assert_eq!(studio.doc().unwrap().text, xml);
        let _ = fs::remove_dir_all(&root);
    }

    #[test]
    fn toml_files_get_an_outline() {
        let root = scratch("toml");
        let file = root.join("libs.versions.toml");
        fs::write(
            &file,
            "[versions]\nagp = \"8.1.0\"\n\n[libraries]\ncore = \"x\"\n",
        )
        .unwrap();

        let mut studio = studio_for(&root);
        studio.request_file(&file);
        let labels: Vec<String> = studio
            .structure()
            .iter()
            .map(|item| item.label.clone())
            .collect();
        assert_eq!(labels, vec!["versions.agp", "libraries.core"]);

        let _ = fs::remove_dir_all(&root);
    }

    #[test]
    fn test_results_ignore_stale_reports() {
        let root = scratch("testreports");
        let dir = root.join("build/test-results/testDebugUnitTest");
        fs::create_dir_all(&dir).unwrap();
        fs::write(
            dir.join("TEST-fresh.xml"),
            r#"<testsuite name="s"><testcase classname="a.NoteTest" name="passes" time="0.01"/></testsuite>"#,
        )
        .unwrap();
        fs::write(
            dir.join("TEST-stale.xml"),
            r#"<testsuite name="s"><testcase classname="a.NoteTest" name="old" time="0.01"><failure>boom</failure></testcase></testsuite>"#,
        )
        .unwrap();

        let mut studio = studio_for(&root);
        let started = std::time::SystemTime::now()
            .duration_since(std::time::UNIX_EPOCH)
            .unwrap()
            .as_secs()
            + 3600;
        // A build that started in the future means every report is stale.
        assert!(studio.load_test_results(&dir, started).is_err());
        assert!(studio.test_suites.is_empty());

        studio.load_test_results(&dir, 0).unwrap();
        assert_eq!(studio.test_suites.len(), 2);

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

    /// RS-057: regex mode finds only matches that satisfy the pattern.
    #[test]
    fn find_in_regex_mode_uses_the_pattern() {
        let root = scratch("find-regex");
        let file = root.join("a.txt");
        fs::write(&file, "alpha 12 beta 345\n").unwrap();

        let mut studio = studio_for(&root);
        studio.request_file(&file);
        studio.find.open = true;
        studio.find.regex = true;
        studio.find.query = r"\d+".to_string();
        studio.refresh_find();
        assert_eq!(studio.find.matches, vec![6, 14]);

        // An invalid pattern has no matches but must not poison the find bar.
        studio.find.query = "(".to_string();
        studio.refresh_find();
        assert!(studio.find.matches.is_empty());

        let _ = fs::remove_dir_all(&root);
    }

    /// RS-058: whole-word mode finds `name` but not `namespace`.
    #[test]
    fn find_in_whole_word_mode_skips_longer_identifiers() {
        let root = scratch("find-words");
        let file = root.join("a.txt");
        fs::write(&file, "name namespace name\n").unwrap();

        let mut studio = studio_for(&root);
        studio.request_file(&file);
        studio.find.open = true;
        studio.find.whole_words = true;
        studio.find.query = "name".to_string();
        studio.refresh_find();
        assert_eq!(studio.find.matches, vec![0, 15]);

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
        // Dirty siblings now open a prompt instead of refusing outright.
        assert_eq!(studio.close_other_tabs(0), Ok(()));
        assert_eq!(studio.close_others_pending(), Some(0));
        assert_eq!(studio.tabs.len(), 2, "dirty tabs must survive until resolved");
        studio.resolve_close_others(false);
        assert_eq!(studio.tabs.len(), 1);
        assert_eq!(studio.tabs[0].path, a);

        let _ = fs::remove_dir_all(&root);
    }

    #[test]
    fn keymap_rebinding_reports_conflicts_and_resets() {
        let root = scratch("keymap-rebind");
        let mut studio = studio_for(&root);

        // Give `save` the chord `find` already uses: accepted, then reported.
        studio.keymap_edit_action = "save".to_string();
        studio.keymap_edit_chord = "Ctrl+F".to_string();
        assert!(studio.keymap_rebind());
        let conflicts = studio.keymap_conflicts();
        assert!(
            conflicts.iter().any(|(chord, actions)| chord == "Ctrl+F"
                && actions.contains(&"save".to_string())
                && actions.contains(&"find".to_string())),
            "conflict not detected: {conflicts:?}"
        );

        // An unknown modifier is rejected and changes nothing.
        studio.keymap_edit_chord = "Meta+S".to_string();
        assert!(!studio.keymap_rebind());
        assert!(studio
            .keymap
            .bindings
            .iter()
            .any(|binding| binding.action == "save"
                && crate::keymap::format_chord(&binding.chord) == "Ctrl+F"));

        // Reset restores the built-in chord and clears the conflict.
        studio.keymap_reset("save");
        assert!(studio.keymap_conflicts().is_empty());
        assert!(studio.keymap.bindings.iter().any(|binding| binding.action == "save"
            && crate::keymap::format_chord(&binding.chord) == "Ctrl+S"));

        studio.keymap_reset_all();
        assert_eq!(studio.keymap.bindings, crate::keymap::default_keymap().bindings);

        let _ = fs::remove_dir_all(&root);
    }

    #[test]
    fn saved_layout_round_trips_and_defaults() {
        let android = layout_entry(ProjectView::Android, true);
        assert_eq!(
            layout_from(&android),
            Some(SavedLayout {
                project_view: ProjectView::Android,
                show_build: true,
            })
        );

        // An unknown future view name falls back to the filesystem tree.
        let unknown = serde_json::json!({ "project_view": "future", "show_build": false });
        assert_eq!(
            layout_from(&unknown),
            Some(SavedLayout {
                project_view: ProjectView::Project,
                show_build: false,
            })
        );
        // A partial entry keeps defaults instead of failing.
        assert_eq!(layout_from(&serde_json::json!({})), Some(SavedLayout::default()));
        assert_eq!(layout_from(&serde_json::json!("text")), None);

        for view in [ProjectView::Project, ProjectView::Android] {
            assert_eq!(ProjectView::from_name(view.name()), view);
        }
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

    /// RS-051: Ctrl+Shift+Backspace returns to the exact location of the
    /// previous edit, including its file and caret offset.
    #[test]
    fn go_to_last_edit_returns_to_the_edit_location() {
        let root = scratch("last-edit");
        let a = root.join("A.kt");
        let b = root.join("B.kt");
        fs::write(&a, "aaa\n").unwrap();
        fs::write(&b, "bbb\n").unwrap();

        let mut studio = studio_for(&root);
        studio.request_file(&a);
        studio.doc_mut().unwrap().set_caret(2, 0);
        studio.note_edit_location();
        studio.request_file(&b);
        studio.doc_mut().unwrap().set_caret(1, 0);
        studio.note_edit_location();

        studio.go_to_last_edit();
        assert_eq!(studio.doc().unwrap().path, a);
        assert_eq!(studio.doc().unwrap().caret, 2);

        let _ = fs::remove_dir_all(&root);
    }

    /// RS-033: one expand then one shrink returns to the starting selection.
    #[test]
    fn extend_then_shrink_selection_round_trips() {
        let root = scratch("extend-selection");
        let file = root.join("A.kt");
        let text = "((foo)) tail";
        fs::write(&file, text).unwrap();

        let mut studio = studio_for(&root);
        studio.request_file(&file);
        studio.doc_mut().unwrap().set_caret(5, 2); // selection 2..5 = "foo"
        let range = |studio: &Studio| {
            let doc = studio.doc().unwrap();
            (doc.caret.min(doc.anchor), doc.caret.max(doc.anchor))
        };
        assert_eq!(range(&studio), (2, 5));

        studio.extend_selection();
        assert_eq!(range(&studio), (1, 6), "expands to the contents level");
        studio.shrink_selection();
        assert_eq!(range(&studio), (2, 5), "shrink reverses the expand");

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
    fn external_project_changes_refresh_the_tree() {
        let root = scratch("project-watch");
        fs::write(root.join("a.kt"), "val a = 1\n").unwrap();
        let mut studio = studio_for(&root);
        assert!(studio.tree.iter().any(|node| node.name == "a.kt"));

        fs::write(root.join("b.kt"), "val b = 2\n").unwrap();
        studio.symbol_index_scanned = true;
        studio.project_poll_at = None; // the poll throttle has elapsed
        studio.poll();
        assert!(
            studio.tree.iter().any(|node| node.name == "b.kt"),
            "created file missing from the tree"
        );
        assert!(!studio.symbol_index_scanned, "the symbol index must rescan");
        assert!(matches!(studio.banner.as_ref(), Some(Banner::Info(_))));

        fs::remove_file(root.join("a.kt")).unwrap();
        studio.project_poll_at = None;
        studio.poll();
        assert!(!studio.tree.iter().any(|node| node.name == "a.kt"));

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
    fn switching_variants_refreshes_kotlin_analysis() {
        use crate::sync::{ProjectModel, Variant};

        let root = scratch("kotlin-variant");
        let module = root.join("app");
        let free_src = module.join("src/free/java");
        let pro_src = module.join("src/pro/java");
        fs::create_dir_all(&free_src).unwrap();
        fs::create_dir_all(&pro_src).unwrap();
        // AGP-style per-variant outputs: the active variant's classes and R jar
        // belong on the analysis classpath, the other flavor's do not.
        let free_classes = module.join("build/intermediates/javac/freeDebug/classes");
        let pro_classes = module.join("build/intermediates/javac/proDebug/classes");
        let free_r = module.join("build/intermediates/compile_r_class_jar/freeDebug/R.jar");
        let pro_r = module.join("build/intermediates/compile_r_class_jar/proDebug/R.jar");
        for dir in [&free_classes, &pro_classes] {
            fs::create_dir_all(dir).unwrap();
        }
        for jar in [&free_r, &pro_r] {
            fs::create_dir_all(jar.parent().unwrap()).unwrap();
            fs::write(jar, b"jar").unwrap();
        }

        let make = |name: &str, flavor: &str, src: &Path| Variant {
            module_path: ":app".into(),
            module_name: "app".into(),
            module_dir: module.clone(),
            name: name.into(),
            build_type: "debug".into(),
            flavors: vec![flavor.into()],
            application_id: "com.example.app".into(),
            resource_dirs: vec![],
            java_dirs: vec![src.to_path_buf()],
            manifests: vec![],
        };
        let model = ProjectModel {
            gradle: "9.5.0".into(),
            agp: None,
            variants: vec![
                make("freeDebug", "free", &free_src),
                make("proDebug", "pro", &pro_src),
            ],
            library_modules: vec![],
        };

        let mut studio = studio_for(&root);
        studio.apply_sync(model);

        let free = match studio.lsp_refresh() {
            Some(LspRefresh::Queued(config)) => config.clone(),
            other => panic!("expected a queued Kotlin refresh, got {other:?}"),
        };
        assert_eq!(free.variant, "freeDebug");
        assert_eq!(free.source_roots, vec![free_src.clone()]);
        assert!(
            free.classpath.contains(&free_classes),
            "{:?}",
            free.classpath
        );
        assert!(free.classpath.contains(&free_r), "{:?}", free.classpath);
        assert!(
            !free.classpath.contains(&pro_classes),
            "pro leaked into free"
        );

        // Switching the run configuration must refresh the analysis inputs.
        studio.select_config(1);
        let pro = match studio.lsp_refresh() {
            Some(LspRefresh::Queued(config)) => config.clone(),
            other => panic!("expected the pro refresh, got {other:?}"),
        };
        assert_eq!(pro.variant, "proDebug");
        assert_eq!(pro.source_roots, vec![pro_src.clone()]);
        assert!(pro.classpath.contains(&pro_classes), "{:?}", pro.classpath);
        assert!(pro.classpath.contains(&pro_r), "{:?}", pro.classpath);
        assert!(
            !pro.classpath.contains(&free_classes),
            "free classes leaked into the pro analysis"
        );

        // The payload the server receives names the active source root only.
        let settings = pro.settings();
        let roots = settings["kotlin"]["sourceRoots"].as_array().unwrap();
        assert!(roots
            .iter()
            .any(|uri| uri.as_str().unwrap().contains("/src/pro/java")));
        assert!(!roots
            .iter()
            .any(|uri| uri.as_str().unwrap().contains("/src/free/java")));

        // Choosing the same configuration again is not a refresh.
        studio.lsp_last_refresh = None;
        studio.select_config(1);
        assert!(
            studio.lsp_refresh().is_none(),
            "the same variant must not refresh twice"
        );

        let _ = fs::remove_dir_all(&root);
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
    fn excluding_a_folder_hides_its_files_from_search() {
        let root = scratch("exclude-folder");
        fs::create_dir_all(root.join("dump")).unwrap();
        fs::write(root.join("dump").join("Unique.kt"), "class UniqueDump\n").unwrap();
        fs::write(root.join("Keep.kt"), "class Keep\n").unwrap();

        let mut studio = studio_for(&root);
        let search = |studio: &mut Studio| {
            studio.open_find_in_files_with("UniqueDump");
            let deadline = std::time::Instant::now() + std::time::Duration::from_secs(10);
            while studio.find_in_files.searching && std::time::Instant::now() < deadline {
                studio.poll_find_in_files();
            }
            assert!(!studio.find_in_files.searching, "search did not finish");
            studio.find_in_files.results.len()
        };

        assert_eq!(search(&mut studio), 1, "the dump file is searched at first");
        studio.exclude_folder(&root.join("dump"));
        assert_eq!(search(&mut studio), 0, "an excluded folder must not be searched");
        studio.include_folder(&root.join("dump"));
        assert_eq!(search(&mut studio), 1, "including it again restores the hit");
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
    fn switching_projects_drops_an_in_flight_find_search() {
        let root = scratch("race-switch-find");
        fs::write(root.join("Old.kt"), "const val RACE_NEEDLE = 1\n").unwrap();
        let other = scratch("race-switch-find-other");
        fs::write(other.join("New.kt"), "val unrelated = 2\n").unwrap();

        let mut studio = studio_for(&root);
        studio.find_in_files.query = "RACE_NEEDLE".to_string();
        studio.find_in_files.case_sensitive = true;
        studio.start_find_in_files();
        // The project switches before the worker's answer is collected.
        studio.load_project(&other);
        let deadline = std::time::Instant::now() + std::time::Duration::from_secs(10);
        while studio.find_in_files.searching && std::time::Instant::now() < deadline {
            studio.poll_find_in_files();
        }
        assert!(!studio.find_in_files.searching, "search did not finish");
        assert!(
            studio.find_in_files.results.is_empty(),
            "the old project's hits landed in the new project: {:?}",
            studio.find_in_files.results
        );

        let _ = fs::remove_dir_all(&root);
        let _ = fs::remove_dir_all(&other);
    }

    #[test]
    fn twenty_rapid_project_switch_sequences_leave_no_stale_state() {
        let first = scratch("race-a");
        let second = scratch("race-b");
        fs::write(first.join("OnlyFirst.kt"), "class OnlyFirst\n").unwrap();
        fs::write(second.join("OnlySecond.kt"), "class OnlySecond\n").unwrap();
        let mut studio = studio_for(&first);

        for round in 0..20 {
            let (current, other) = if round % 2 == 0 {
                (&first, &second)
            } else {
                (&second, &first)
            };
            // Rapid churn while the project is open: create, rename, delete.
            let file = current.join(format!("Race{round}.kt"));
            fs::write(&file, format!("class Race{round}\n")).unwrap();
            let moved = current.join(format!("Moved{round}.kt"));
            fs::rename(&file, &moved).unwrap();
            fs::remove_file(&moved).unwrap();

            studio.load_project(other);
            assert_eq!(studio.project.as_deref(), Some(other.as_path()));
            assert!(studio.tabs.is_empty(), "round {round}: stale tab");
            assert!(studio.configs.is_empty(), "round {round}: stale config");
            assert!(matches!(studio.sync, SyncState::Never));
            for node in &studio.tree {
                assert!(
                    node.path.exists(),
                    "round {round}: stale tree entry {}",
                    node.path.display()
                );
            }
        }

        let _ = fs::remove_dir_all(&first);
        let _ = fs::remove_dir_all(&second);
    }

    #[cfg(windows)]
    #[test]
    fn switching_projects_stops_a_running_build() {
        let first = scratch("race-switch-run");
        let second = scratch("race-switch-run-other");
        let mut studio = studio_for(&first);
        let (_tx, rx) = channel();
        let child = spawn_sleeper();
        let pid = child.id();
        studio.run = Some(Run {
            task: ":app:assembleDebug".to_string(),
            phase: RunPhase::Running,
            exit_code: None,
            log: LogBuffer::new(),
            started: Some(std::time::Instant::now()),
            child: Some(child),
            pid,
            rx,
        });

        studio.load_project(&second);
        assert!(studio.run.is_none(), "the run handle survived the switch");
        assert!(
            !process_alive(pid),
            "build process {pid} survived the project switch"
        );

        let _ = fs::remove_dir_all(&first);
        let _ = fs::remove_dir_all(&second);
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

    fn write_project_file(root: &Path, relative: &str, text: &str) -> PathBuf {
        let path = root.join(relative);
        fs::create_dir_all(path.parent().unwrap()).unwrap();
        fs::write(&path, text).unwrap();
        path
    }

    fn interop_variant(root: &Path) -> crate::sync::Variant {
        crate::sync::Variant {
            module_path: ":app".into(),
            module_name: "app".into(),
            module_dir: root.to_path_buf(),
            name: "debug".into(),
            build_type: "debug".into(),
            flavors: vec![],
            application_id: "com.example.interop".into(),
            resource_dirs: vec![],
            java_dirs: vec![
                root.join("app/src/main/java"),
                root.join("app/src/main/kotlin"),
            ],
            manifests: vec![],
        }
    }

    #[test]
    fn interop_navigation_follows_java_to_kotlin_and_back() {
        use crate::sync::ProjectModel;
        let root = scratch("interop");
        let java_caller = write_project_file(
            &root,
            "app/src/main/java/com/example/JavaCaller.java",
            "package com.example;\nclass JavaCaller {\n    void run() {\n        getFoo();\n    }\n}\n",
        );
        let kotlin_callee = write_project_file(
            &root,
            "app/src/main/kotlin/com/example/KotlinCallee.kt",
            "package com.example\nclass KotlinCallee {\n    val foo = 1\n}\n",
        );
        let java_callee = write_project_file(
            &root,
            "app/src/main/java/com/example/JavaCallee.java",
            "package com.example;\nclass JavaCallee {\n    static JavaCallee create() { return null; }\n}\n",
        );
        let kotlin_caller = write_project_file(
            &root,
            "app/src/main/kotlin/com/example/KotlinCaller.kt",
            "package com.example\nfun use() {\n    JavaCallee.create()\n}\n",
        );

        let mut studio = studio_for(&root);
        studio.apply_sync(ProjectModel {
            gradle: "9.5.0".into(),
            agp: Some("9.3.1".into()),
            variants: vec![interop_variant(&root)],
            library_modules: vec![],
        });

        // Java caller -> Kotlin property.
        studio.request_file(&java_caller);
        let offset = studio.doc().unwrap().text.find("getFoo").unwrap();
        studio.goto_declaration_at(&java_caller, offset).unwrap();
        assert_eq!(studio.doc().unwrap().path, kotlin_callee);
        assert_eq!(studio.cursor.0, 3, "landed on the `val foo` line");

        // Kotlin caller -> Java declaration.
        studio.request_file(&kotlin_caller);
        let offset = studio.doc().unwrap().text.find("JavaCallee").unwrap();
        studio.goto_declaration_at(&kotlin_caller, offset).unwrap();
        assert_eq!(studio.doc().unwrap().path, java_callee);

        let _ = fs::remove_dir_all(&root);
    }

    #[test]
    fn interop_navigation_prefers_the_origin_module_and_exposes_ambiguity() {
        use crate::sync::ProjectModel;
        let root = scratch("interop-module");
        let java_caller = write_project_file(
            &root,
            "app/src/main/java/com/example/JavaCaller.java",
            "package com.example;\nclass JavaCaller {\n    Dup dup;\n}\n",
        );
        let app_dup = write_project_file(
            &root,
            "app/src/main/java/com/example/app/Dup.java",
            "package com.example.app;\nclass Dup {}\n",
        );
        write_project_file(
            &root,
            "feature/src/main/kotlin/com/example/feature/Dup.kt",
            "package com.example.feature\nclass Dup\n",
        );
        let other_caller = write_project_file(
            &root,
            "other/src/main/java/com/example/other/OtherCaller.java",
            "package com.example.other;\nclass OtherCaller {\n    Dup dup;\n}\n",
        );

        let mut studio = studio_for(&root);
        studio.apply_sync(ProjectModel {
            gradle: "9.5.0".into(),
            agp: Some("9.3.1".into()),
            variants: vec![interop_variant(&root)],
            library_modules: vec![],
        });

        // Same class name in another module: the origin module wins.
        studio.request_file(&java_caller);
        let offset = studio.doc().unwrap().text.find("Dup").unwrap();
        studio.goto_declaration_at(&java_caller, offset).unwrap();
        assert_eq!(studio.doc().unwrap().path, app_dup);

        // A caller outside both modules gets the chooser instead of a guess.
        studio.request_file(&other_caller);
        let offset = studio.doc().unwrap().text.find("Dup").unwrap();
        studio.goto_declaration_at(&other_caller, offset).unwrap();
        assert!(studio.declaration_candidates_open);
        assert_eq!(studio.declaration_candidates.len(), 2);
        assert_eq!(studio.doc().unwrap().path, other_caller);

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
    fn local_completion_ranks_receiver_and_inserts_at_caret() {
        let root = scratch("local-completion");
        let src = root.join("app/src/main/kotlin");
        fs::create_dir_all(&src).unwrap();
        fs::write(
            src.join("Repository.kt"),
            "open class BaseRepository {\n    fun save() {}\n}\n\
             class Repository : BaseRepository() {\n    fun save() {}\n}\n\
             class Other {\n    fun save() {}\n}\n",
        )
        .unwrap();
        let edit = src.join("Main.kt");
        let text = "fun main() {\n    val repository = Repository()\n    repository.\n}\n";
        fs::write(&edit, text).unwrap();

        let mut studio = studio_for(&root);
        studio.request_file(&edit);
        let caret = text.find("repository.").unwrap() + "repository.".len();
        studio.doc_mut().unwrap().caret = caret;
        studio.doc_mut().unwrap().anchor = caret;

        studio.complete_at_caret().unwrap();
        assert!(studio.completion_open);
        assert_eq!(studio.completions[0].label, "save");
        assert!(studio.completions[0]
            .detail
            .as_deref()
            .unwrap_or("")
            .contains("Repository"));
        assert!(!studio
            .completions
            .iter()
            .any(|item| item.detail.as_deref().unwrap_or("").starts_with("Other")));

        studio.apply_completion(0);
        assert!(studio.doc().unwrap().text.contains("repository.save()"));

        let _ = fs::remove_dir_all(&root);
    }

    #[test]
    fn change_signature_previews_typed_overload_and_skips_other() {
        let root = scratch("change-signature");
        let source = root.join("app/src/main/kotlin/Greet.kt");
        fs::create_dir_all(source.parent().unwrap()).unwrap();
        fs::write(root.join("settings.gradle.kts"), "").unwrap();
        let text = "package demo\n\nfun greet(name: String, times: Int = 1) {\n    greet(\"a\")\n}\n\nfun greet(id: Int, name: String) {\n    greet(1, \"b\")\n}\n";
        fs::write(&source, text).unwrap();

        let mut studio = studio_for(&root);
        studio.change_signature_method = "greet".to_string();
        studio.preview_change_signature_change(crate::signaturechange::Change::Reorder(1, 0));

        let edits: Vec<_> = studio
            .change_signature_preview
            .iter()
            .filter(|site| site.skipped.is_none())
            .collect();
        assert_eq!(edits.len(), 1, "only the matching overload is rewritten");
        assert_eq!(edits[0].before, "    greet(\"a\")");
        assert_eq!(edits[0].after, "    greet(1, \"a\")");

        let skipped: Vec<_> = studio
            .change_signature_preview
            .iter()
            .filter(|site| site.skipped.is_some())
            .collect();
        assert_eq!(skipped.len(), 1);
        assert_eq!(skipped[0].before, "    greet(1, \"b\")");
        assert!(skipped[0]
            .skipped
            .as_deref()
            .unwrap()
            .contains("not compatible"));

        studio.apply_change_signature().unwrap();
        let changed = fs::read_to_string(&source).unwrap();
        assert!(changed.contains("fun greet(times: Int = 1, name: String) {"));
        assert!(changed.contains("    greet(1, \"a\")"));
        assert!(
            changed.contains("    greet(1, \"b\")"),
            "other overload untouched: {changed}"
        );

        let _ = fs::remove_dir_all(&root);
    }

    #[test]
    fn extract_method_reports_signature_and_refusal() {
        let root = scratch("extract-method");
        let file = root.join("Main.kt");
        let source =
            "fun main() {\n    val base = 2\n    val doubled = base * 2\n    println(doubled)\n}\n";
        fs::write(&file, source).unwrap();
        let mut studio = studio_for(&root);
        studio.request_file(&file);

        let (start, end) = char_span(source, "val doubled = base * 2\n    println(doubled)");
        studio.doc_mut().unwrap().set_caret(end, start);
        studio.extract_method_name = "compute".to_string();

        let preview = studio
            .extract_method_preview()
            .expect("preview")
            .expect("safe preview");
        assert_eq!(preview.header, "private fun compute(base: Any): Any");
        assert_eq!(preview.inputs, ["base"]);

        studio.apply_extract_method().expect("extract");
        let text = studio.doc().unwrap().text.clone();
        assert!(text.contains("val result = compute(base)"), "{text}");
        assert!(
            text.contains("private fun compute(base: Any): Any"),
            "{text}"
        );
        assert!(text.contains("return println(doubled)"), "{text}");
        match &studio.banner {
            Some(Banner::Info(message)) => assert!(
                message.contains("private fun compute(base: Any): Any"),
                "{message}"
            ),
            other => panic!("expected info banner, got {other:?}"),
        }

        let hazard = "fun guarded(x: Int): Int {\n    if (x > 0) return 1\n    return 0\n}\n";
        let hazard_file = root.join("Guard.kt");
        fs::write(&hazard_file, hazard).unwrap();
        studio.request_file(&hazard_file);
        let (start, end) = char_span(hazard, "if (x > 0) return 1");
        studio.doc_mut().unwrap().set_caret(end, start);
        studio.extract_method_name = "guard".to_string();

        let preview = studio
            .extract_method_preview()
            .expect("hazard preview")
            .expect_err("hazard refused");
        assert!(preview.contains("return/break/continue"), "{preview}");
        let before = studio.doc().unwrap().text.clone();
        let error = studio.apply_extract_method().expect_err("refused");
        assert!(error.contains("return/break/continue"), "{error}");
        assert_eq!(studio.doc().unwrap().text, before);

        let _ = fs::remove_dir_all(&root);
    }

    #[test]
    fn introduce_var_validates_branch_scope_and_repeated_calls() {
        let root = scratch("introduce-var");
        let file = root.join("Main.kt");
        let source = "fun main() {\n    val x = next() + next()\n    println(x)\n}\n";
        fs::write(&file, source).unwrap();
        let mut studio = studio_for(&root);
        studio.request_file(&file);

        // Extracting a call would run it once instead of twice.
        let (start, end) = char_span(source, "next()");
        studio.doc_mut().unwrap().set_caret(end, start);
        studio.introduce_var_name = "first".to_string();
        let error = studio.apply_introduce_var().expect_err("repeated call");
        assert!(error.starts_with("Cannot introduce"), "{error}");
        assert_eq!(studio.doc().unwrap().text, source);

        // Hoisting out of the `if` would run the expression even when skipped.
        let guarded = "fun pick(ready: Boolean, value: Int) {\n    if (ready) println(value)\n}\n";
        let guarded_file = root.join("Guarded.kt");
        fs::write(&guarded_file, guarded).unwrap();
        studio.request_file(&guarded_file);
        let (start, end) = char_span(guarded, "value");
        studio.doc_mut().unwrap().set_caret(end, start);
        studio.introduce_var_name = "v".to_string();
        let error = studio.apply_introduce_var().expect_err("branch guard");
        assert!(error.starts_with("Cannot introduce"), "{error}");
        assert_eq!(studio.doc().unwrap().text, guarded);

        // One scope, pure expression, repeated use: the val is introduced once.
        let clean = "fun total(price: Int, count: Int): Int {\n    return price * count + price * count\n}\n";
        let clean_file = root.join("Clean.kt");
        fs::write(&clean_file, clean).unwrap();
        studio.request_file(&clean_file);
        let (start, end) = char_span(clean, "price * count");
        studio.doc_mut().unwrap().set_caret(end, start);
        studio.introduce_var_name = "unit".to_string();
        studio.apply_introduce_var().expect("introduce");
        assert_eq!(
            studio.doc().unwrap().text,
            "fun total(price: Int, count: Int): Int {\n    val unit = price * count\n    return unit + unit\n}\n"
        );

        let _ = fs::remove_dir_all(&root);
    }

    #[test]
    fn surround_derives_catch_types_from_the_selected_calls() {
        let root = scratch("surround-typed");
        let file = root.join("a.kt");
        let source = "fun main(text: String) {\n    Integer.parseInt(text)\n}\n";
        fs::write(&file, source).unwrap();
        let mut studio = studio_for(&root);
        studio.request_file(&file);
        let (start, end) = char_span(source, "Integer.parseInt(text)");
        studio.doc_mut().unwrap().set_caret(end, start);
        let index = crate::surround::templates()
            .iter()
            .position(|template| template.label == "try / catch")
            .unwrap();
        studio.apply_surround(index);
        let text = studio.doc().unwrap().text.clone();
        assert!(text.contains("try {"), "{text}");
        assert!(
            text.contains("} catch (e: NumberFormatException) {"),
            "{text}"
        );

        // An unknown call keeps the generic fallback so the result compiles.
        let unknown = root.join("b.kt");
        let unknown_source = "fun other() {\n    mystery()\n}\n";
        fs::write(&unknown, unknown_source).unwrap();
        studio.request_file(&unknown);
        let (start, end) = char_span(unknown_source, "mystery()");
        studio.doc_mut().unwrap().set_caret(end, start);
        studio.apply_surround(index);
        let text = studio.doc().unwrap().text.clone();
        assert!(text.contains("} catch (e: Exception) {"), "{text}");

        let _ = fs::remove_dir_all(&root);
    }

    #[cfg(windows)]
    #[test]
    fn rebuild_active_reruns_the_wrapper_task_without_deploying() {
        let root = scratch("rebuild-active");
        let recorded = root.join("args.txt");
        // A stand-in wrapper records its command line; no Gradle is installed.
        fs::write(
            root.join("gradlew.bat"),
            format!("@echo off\r\necho %* > \"{}\"\r\n", recorded.display()),
        )
        .unwrap();
        let mut studio = studio_for(&root);
        studio.use_custom = true;
        studio.custom_task = "assembleDebug".to_string();
        studio.gradle_offline = true;

        studio.rebuild_active().expect("wrapper spawns");

        let mut args = String::new();
        for _ in 0..200 {
            if let Ok(text) = fs::read_to_string(&recorded) {
                if text.contains("assembleDebug") {
                    args = text;
                    break;
                }
            }
            thread::sleep(std::time::Duration::from_millis(10));
        }
        assert!(args.contains("--console=plain"), "{args:?}");
        assert!(args.contains("--rerun-tasks"), "{args:?}");
        assert!(args.contains("--offline"), "{args:?}");
        assert!(args.contains("assembleDebug"), "{args:?}");
        assert!(!args.contains("install"), "nothing is deployed: {args:?}");
        assert!(!args.contains("adb"), "no device command: {args:?}");

        let _ = fs::remove_dir_all(&root);
    }

    #[test]
    fn inline_var_reports_shadowing_and_duplicate_side_effects() {
        let root = scratch("inline-var");
        let shadowed =
            "fun main() {\n    val x = 1\n    println(x)\n    val x = 2\n    println(x)\n}\n";
        let file = root.join("Main.kt");
        fs::write(&file, shadowed).unwrap();
        let mut studio = studio_for(&root);
        studio.request_file(&file);
        studio.inline_var_name = "x".to_string();

        let error = studio.apply_inline_var().expect_err("shadowed");
        assert!(error.contains("shadowed"), "{error}");
        assert_eq!(studio.doc().unwrap().text, shadowed);

        let hazard = "fun load(): Int {\n    val value = next()\n    println(value)\n    println(value)\n    return 0\n}\n";
        let hazard_file = root.join("Hazard.kt");
        fs::write(&hazard_file, hazard).unwrap();
        studio.request_file(&hazard_file);
        studio.inline_var_name = "value".to_string();

        let error = studio.apply_inline_var().expect_err("side effects");
        assert!(error.contains("side effects"), "{error}");
        assert_eq!(studio.doc().unwrap().text, hazard);

        let clean = "fun pure(): Int {\n    val base = 1 + 2\n    return base * 2\n}\n";
        let clean_file = root.join("Clean.kt");
        fs::write(&clean_file, clean).unwrap();
        studio.request_file(&clean_file);
        studio.inline_var_name = "base".to_string();
        studio.apply_inline_var().expect("pure inline");
        assert_eq!(
            studio.doc().unwrap().text,
            "fun pure(): Int {\n    return (1 + 2) * 2\n}\n"
        );

        let _ = fs::remove_dir_all(&root);
    }

    #[test]
    fn load_snapshots_parses_console_list_for_the_selected_avd() {
        let root = scratch("snapshots");
        let mut studio = studio_for(&root);
        studio.snapshot_avd = "Pixel_7".to_string();
        studio.snapshot_output = "\
Snapshots:
default_boot   1.2 GB   3 days
clean_state    512 MB   1 day
not a snapshot line
"
        .to_string();

        studio.load_snapshots();

        let names: Vec<&str> = studio
            .snapshots
            .iter()
            .map(|snapshot| snapshot.name.as_str())
            .collect();
        assert_eq!(names, vec!["clean_state", "default_boot"]);
        assert!(studio
            .snapshots
            .iter()
            .all(|snapshot| snapshot.avd == "Pixel_7"));
        assert_eq!(studio.snapshots[0].size_bytes, 512 * 1024 * 1024);
        assert_eq!(studio.snapshots[0].age_days, 1);
        assert!(studio.snapshots[1].size_bytes > 1_000_000_000);
        assert_eq!(studio.snapshots[1].age_days, 3);

        // Unparsable output keeps the list empty and says so.
        studio.snapshot_output = "no snapshots here".to_string();
        studio.load_snapshots();
        assert!(studio.snapshots.is_empty());
        match &studio.banner {
            Some(Banner::Info(message)) => assert!(message.contains("No snapshots"), "{message}"),
            other => panic!("expected info banner, got {other:?}"),
        }

        let _ = fs::remove_dir_all(&root);
    }

    #[test]
    fn create_new_file_writes_the_typed_path_and_opens_it() {
        let root = scratch("new-file");
        fs::create_dir_all(root.join("app/src/main/java/com/demo")).unwrap();
        fs::write(root.join("settings.gradle.kts"), "").unwrap();
        let mut studio = studio_for(&root);
        studio.new_file_query = "app/src/main/java/com/demo/Extra.kt".to_string();

        studio.create_new_file().expect("create the file");

        let path = root.join("app/src/main/java/com/demo/Extra.kt");
        assert!(path.is_file());
        assert_eq!(studio.doc().map(|doc| doc.path.clone()), Some(path.clone()));
        assert!(!studio.new_file_open);
        assert_eq!(
            fs::read_to_string(&path).unwrap(),
            "package com.demo\n\nclass Extra {\n}\n"
        );

        // A resource folder and file name are validated before anything is written.
        fs::create_dir_all(root.join("app/src/main/res/layout")).unwrap();
        studio.new_file_query = "app/src/main/res/layout/Bad-Name.xml".to_string();
        let error = studio.create_new_file().expect_err("invalid resource name");
        assert!(error.contains("Bad-Name"), "{error}");
        assert!(!root.join("app/src/main/res/layout/Bad-Name.xml").exists());

        // A path outside the project is refused by the write boundary.
        studio.new_file_query = "../escaped-from-new-file-test.kt".to_string();
        let error = studio.create_new_file().expect_err("outside the project");
        assert!(error.contains(".."), "{error}");
        assert!(!root
            .parent()
            .unwrap()
            .join("escaped-from-new-file-test.kt")
            .exists());

        let _ = fs::remove_dir_all(&root);
    }

    #[test]
    fn generate_overrides_inserts_the_active_file_language() {
        let root = scratch("generate-overrides-language");
        fs::write(
            root.join("Base.java"),
            "public abstract class Base {\n    public abstract String greet(String name);\n}\n",
        )
        .unwrap();
        let child_java = root.join("Child.java");
        fs::write(&child_java, "public class Child extends Base {\n}\n").unwrap();
        fs::write(
            root.join("Base.kt"),
            "open class KotlinBase {\n    open fun greet(name: String): String = name\n}\n",
        )
        .unwrap();
        let child_kotlin = root.join("Child.kt");
        fs::write(&child_kotlin, "class KotlinChild : KotlinBase() {\n}\n").unwrap();

        let mut studio = studio_for(&root);

        // A Java file gets Java overrides.
        studio.request_file(&child_java);
        studio.cursor = (2, 1);
        studio.open_generate_overrides();
        assert!(studio.generate_overrides_open, "no members offered for Java");
        studio.apply_generate_overrides().unwrap();
        let java = studio.doc().unwrap().text.clone();
        assert!(
            java.contains("@Override\npublic String greet(String name) {"),
            "{java}"
        );
        assert!(!java.contains("fun "), "Kotlin leaked into Java: {java}");

        // A Kotlin file gets Kotlin overrides.
        studio.request_file(&child_kotlin);
        studio.cursor = (2, 1);
        studio.open_generate_overrides();
        assert!(studio.generate_overrides_open, "no members offered for Kotlin");
        studio.apply_generate_overrides().unwrap();
        let kotlin = studio.doc().unwrap().text.clone();
        assert!(
            kotlin.contains("override fun greet(name: String): String {"),
            "{kotlin}"
        );
        assert!(!kotlin.contains("@Override"), "Java leaked into Kotlin: {kotlin}");

        let _ = fs::remove_dir_all(&root);
    }

    #[test]
    fn generate_overrides_refuses_unknown_extension_without_editing() {
        let root = scratch("generate-overrides-unknown");
        fs::write(
            root.join("Base.kt"),
            "open class Base {\n    open fun greet() {}\n}\n",
        )
        .unwrap();
        let file = root.join("Child.txt");
        let original = "class Child : Base {\n}\n";
        fs::write(&file, original).unwrap();

        let mut studio = studio_for(&root);
        studio.request_file(&file);
        studio.cursor = (2, 1);
        studio.open_generate_overrides();
        assert!(
            studio.generate_overrides_open,
            "members should be offered before the language check"
        );

        studio.apply_generate_overrides().unwrap();

        assert_eq!(
            studio.doc().unwrap().text,
            original,
            "document must stay unchanged"
        );
        match &studio.banner {
            Some(Banner::Error(message)) => {
                assert!(message.contains("unsupported file type"), "{message}");
            }
            other => panic!("expected error banner, got {other:?}"),
        }

        let _ = fs::remove_dir_all(&root);
    }

    #[test]
    fn implement_members_substitutes_inherited_generics_and_refuses_mismatch() {
        let root = scratch("implement-members-generic");
        fs::write(
            root.join("Base.kt"),
            "interface Base<T> {\n    fun put(item: T)\n    fun get(): List<T>\n}\n",
        )
        .unwrap();
        let impl_file = root.join("Impl.kt");
        fs::write(
            &impl_file,
            "class Impl : Base<String> {\n    override fun get(): List<String> {\n        return emptyList()\n    }\n}\n",
        )
        .unwrap();
        let bad_file = root.join("Bad.kt");
        let bad = "class Bad : Base<String, Int> {\n}\n";
        fs::write(&bad_file, bad).unwrap();

        let mut studio = studio_for(&root);

        // A generic interface is offered with the class's type argument.
        studio.request_file(&impl_file);
        studio.cursor = (1, 1);
        studio.open_implement_members();
        assert!(studio.implement_members_open, "banner: {:?}", studio.banner);
        assert_eq!(studio.implement_members_members.len(), 1);
        assert_eq!(
            studio.implement_members_members[0].signature,
            "fun put(item: String)"
        );
        studio.apply_implement_members().unwrap();
        let implemented = studio.doc().unwrap().text.clone();
        assert!(
            implemented.contains("override fun put(item: String) { TODO() }"),
            "{implemented}"
        );
        assert!(!implemented.contains("put(item: T)"), "{implemented}");

        // A mismatched type argument count is refused with the reason and
        // leaves the document alone.
        studio.request_file(&bad_file);
        studio.cursor = (1, 1);
        studio.open_implement_members();
        assert!(!studio.implement_members_open);
        match &studio.banner {
            Some(Banner::Error(message)) => {
                assert!(message.contains("expected 1 type argument"), "{message}");
                assert!(message.contains("found 2"), "{message}");
            }
            other => panic!("expected error banner, got {other:?}"),
        }
        let error = studio.apply_implement_members().expect_err("refused");
        assert!(error.contains("expected 1 type argument"), "{error}");
        assert_eq!(
            studio.doc().unwrap().text,
            bad,
            "document must stay unchanged"
        );

        let _ = fs::remove_dir_all(&root);
    }

    #[test]
    fn optimize_imports_removes_only_safely_unused_imports() {
        let root = scratch("optimize-imports");
        let file = root.join("Main.kt");
        let source = "\
import java.util.List
import java.util.ArrayList
import com.example.name
import a.b.C
import x.y.C

fun main() {
    val names: List<String> = emptyList()
    val text = \"$name\"
}
";
        fs::write(&file, source).unwrap();

        let mut studio = studio_for(&root);
        studio.request_file(&file);
        studio.optimize_imports_active();

        let optimized = studio.doc().unwrap().text.clone();
        assert!(
            !optimized.contains("import java.util.ArrayList"),
            "{optimized}"
        );
        assert!(optimized.contains("import java.util.List"), "{optimized}");
        assert!(
            optimized.contains("import com.example.name"),
            "template-referenced import was removed: {optimized}"
        );
        // Ambiguous imports stay: removing either could change resolution.
        assert!(optimized.contains("import a.b.C"), "{optimized}");
        assert!(optimized.contains("import x.y.C"), "{optimized}");
        assert_eq!(
            optimized,
            source.replace("import java.util.ArrayList\n", "")
        );
        match &studio.banner {
            Some(Banner::Info(message)) => assert!(message.contains("Removed 1"), "{message}"),
            other => panic!("expected info banner, got {other:?}"),
        }

        // The whole cleanup is one undo step.
        assert!(studio.doc_mut().unwrap().undo().is_some());
        assert_eq!(studio.doc().unwrap().text, source);

        let _ = fs::remove_dir_all(&root);
    }

    #[test]
    fn composite_builds_discover_nested_includes_with_their_own_names() {
        let root = scratch("composite-nested");
        fs::write(
            root.join("settings.gradle.kts"),
            "rootProject.name = \"main-app\"\nincludeBuild(\"build-logic\")\nincludeBuild(\"feature/x\")\n",
        )
        .unwrap();
        fs::create_dir_all(root.join("build-logic")).unwrap();
        fs::write(
            root.join("build-logic/settings.gradle.kts"),
            "rootProject.name = \"logic-build\"\n",
        )
        .unwrap();
        fs::create_dir_all(root.join("feature/x")).unwrap();
        fs::write(
            root.join("feature/x/settings.gradle.kts"),
            "rootProject.name = \"feature-x\"\nincludeBuild(\"../nested\")\n",
        )
        .unwrap();
        fs::create_dir_all(root.join("feature/nested")).unwrap();
        fs::write(
            root.join("feature/nested/settings.gradle.kts"),
            "rootProject.name = \"nested-build\"\nincludeBuild(\"../x\")\n",
        )
        .unwrap();

        let studio = studio_for(&root);
        let builds = studio.composite_builds();
        let names: Vec<&str> = builds.iter().map(|build| build.name.as_str()).collect();
        assert_eq!(names, vec!["logic-build", "feature-x", "nested-build"]);
        assert!(builds
            .iter()
            .any(|build| build.path.ends_with("feature/nested")));
        // The main build is not an included build.
        let main_root = crate::compositebuild::normalize_path(".", &root.display().to_string());
        assert!(builds.iter().all(|build| build.path != main_root));
        assert!(!names.contains(&"main-app"));
        // The feature/x <-> feature/nested cycle terminates without duplicates.
        assert_eq!(builds.len(), 3);

        let _ = fs::remove_dir_all(&root);
    }

    #[test]
    fn source_roots_include_generated_roots_from_the_model() {
        let root = scratch("source-roots-model");
        let shared = root.join("build/generated/kotlin/com/example");
        fs::create_dir_all(&shared).unwrap();
        fs::write(shared.join("Shared.kt"), "package com.example\nclass Shared\n").unwrap();
        let debug = root.join("build/generated/source/kapt/debug/com/example");
        fs::create_dir_all(&debug).unwrap();
        fs::write(
            debug.join("Foo_Impl.java"),
            "package com.example;\nclass Foo_Impl {}\n",
        )
        .unwrap();
        let release = root.join("build/generated/source/kapt/release/com/example");
        fs::create_dir_all(&release).unwrap();
        fs::write(
            release.join("Bar_Impl.java"),
            "package com.example;\nclass Bar_Impl {}\n",
        )
        .unwrap();

        let studio = studio_for(&root);
        let has = |roots: &[crate::sourceroots::SourceRoot], suffix: &str| {
            roots
                .iter()
                .any(|root| root.path.replace('\\', "/").ends_with(suffix))
        };

        // The shared generated root is navigable from every variant.
        let debug_roots = studio.navigable_source_roots("debug");
        assert!(has(&debug_roots, "build/generated/kotlin"));
        assert!(has(&debug_roots, "build/generated/source/kapt/debug"));
        assert!(!has(&debug_roots, "build/generated/source/kapt/release"));

        let release_roots = studio.navigable_source_roots("release");
        assert!(has(&release_roots, "build/generated/kotlin"));
        assert!(!has(&release_roots, "build/generated/source/kapt/debug"));
        assert!(has(&release_roots, "build/generated/source/kapt/release"));

        // Scanning stays on active: the shared generated root is not active,
        // and a variant-specific generated root only is for its variant.
        let active_debug = studio.active_source_roots("debug");
        assert!(has(&active_debug, "build/generated/source/kapt/debug"));
        assert!(!has(&active_debug, "build/generated/kotlin"));

        // Generated classes resolve through find_class after their task ran.
        let foo = studio
            .find_source_class_in("Foo_Impl", "debug")
            .expect("debug generated class");
        assert!(foo.generated);
        assert_eq!(foo.kind, "kapt");
        assert!(studio.find_source_class_in("Foo_Impl", "release").is_none());
        assert!(studio
            .find_source_class_in("com.example.Shared", "release")
            .is_some());

        let _ = fs::remove_dir_all(&root);
    }

    #[test]
    fn add_dependency_verifies_the_sync_and_rolls_back_on_failure() {
        let root = scratch("add-dependency-verified");
        fs::create_dir_all(root.join("app")).unwrap();
        let build_file = root.join("app/build.gradle.kts");
        fs::write(&build_file, "plugins {\n}\n\ndependencies {\n}\n").unwrap();

        let mut studio = studio_for(&root);
        studio.configs.push(RunConfig {
            label: "app debug".to_string(),
            task: ":app:assembleDebug".to_string(),
            module: ":app".to_string(),
            variant: "debug".to_string(),
            module_dir: root.join("app"),
            application_id: "com.example".to_string(),
        });
        studio.add_dependency_coordinate = "com.example:beta:2.0".to_string();
        studio.add_dependency_configuration = "implementation".to_string();
        studio.preview_add_dependency().unwrap();

        // The listing resolves the coordinate: the edit stays, once.
        studio.dependency_lines = vec!["+--- com.example:beta:2.0".to_string()];
        studio.apply_add_dependency().unwrap();
        let added = fs::read_to_string(&build_file).unwrap();
        assert_eq!(added.matches("com.example:beta:2.0").count(), 1, "{added}");
        assert!(
            added.contains("implementation(\"com.example:beta:2.0\")"),
            "{added}"
        );
        assert!(studio.add_dependency_edit.is_none());

        // A listing without it restores the original text and reports why.
        studio.add_dependency_coordinate = "com.example:gamma:3.0".to_string();
        studio.preview_add_dependency().unwrap();
        let before = fs::read_to_string(&build_file).unwrap();
        studio.dependency_lines = vec!["+--- com.example:other:1.0".to_string()];
        let error = studio.apply_add_dependency().unwrap_err();
        assert!(error.contains("did not resolve"), "{error}");
        assert_eq!(fs::read_to_string(&build_file).unwrap(), before);
        match &studio.banner {
            Some(Banner::Error(message)) => {
                assert!(message.contains("did not resolve"), "{message}")
            }
            other => panic!("expected error banner, got {other:?}"),
        }

        let _ = fs::remove_dir_all(&root);
    }

    #[test]
    fn sync_report_keeps_dependency_edges() {
        let root = scratch("sync-report");
        let mut studio = studio_for(&root);

        // Stub sync output: one module with a library project dependency and
        // one external Maven dependency.
        let report = crate::sync::SyncReport {
            model: crate::sync::ProjectModel {
                gradle: "8.7".to_string(),
                agp: Some("8.1.0".to_string()),
                variants: Vec::new(),
                library_modules: vec![":shared".to_string()],
            },
            dependencies: vec![
                crate::sync::Dependency {
                    owner: ":app".to_string(),
                    target: ":shared".to_string(),
                    project: true,
                },
                crate::sync::Dependency {
                    owner: ":app".to_string(),
                    target: "androidx.core:core-ktx:1.12.0".to_string(),
                    project: false,
                },
            ],
        };

        studio.apply_sync_report(report);

        assert!(matches!(studio.sync, SyncState::Ready { .. }));
        let summary = studio.synced_summary().unwrap();
        assert!(summary.contains("Gradle 8.7"), "{summary}");
        assert!(summary.contains("1 library module"), "{summary}");
        assert_eq!(studio.sync_dependencies.len(), 2);
        assert_eq!(studio.sync_dependencies[0].label(), ":app -> :shared");
        assert!(studio.sync_dependencies[0].project);
        assert_eq!(
            studio.sync_dependencies[1].label(),
            ":app -> androidx.core:core-ktx:1.12.0"
        );
        assert!(!studio.sync_dependencies[1].project);

        // Applying a bare model (old callers) clears edges it cannot know.
        studio.apply_sync(crate::sync::ProjectModel {
            gradle: "8.7".to_string(),
            agp: None,
            variants: Vec::new(),
            library_modules: Vec::new(),
        });
        assert!(studio.sync_dependencies.is_empty());

        let _ = fs::remove_dir_all(&root);
    }

    #[test]
    fn agp_upgrade_applies_only_selected_matching_edits() {
        let root = scratch("agp-upgrade-selected");
        let root_file = root.join("build.gradle");
        fs::write(
            &root_file,
            "dependencies {\n    classpath 'com.android.tools.build:gradle:8.2.0'\n}\n",
        )
        .unwrap();
        fs::create_dir_all(root.join("app")).unwrap();
        let app_file = root.join("app/build.gradle.kts");
        fs::write(
            &app_file,
            "plugins {\n    id(\"com.android.application\") version \"8.2.0\"\n}\n",
        )
        .unwrap();
        fs::create_dir_all(root.join("feature")).unwrap();
        let feature_file = root.join("feature/build.gradle.kts");
        fs::write(
            &feature_file,
            "plugins {\n    id(\"com.android.library\") version \"8.2.0\"\n}\n",
        )
        .unwrap();

        let mut studio = studio_for(&root);
        studio.open_agp_upgrade();
        assert_eq!(studio.agp_plan.len(), 3, "{:?}", studio.agp_plan);
        assert!(studio.agp_upgrade_selected.iter().all(|chosen| *chosen));

        // Deselect the feature edit and make the selected app edit stale.
        let feature_index = studio
            .agp_plan
            .iter()
            .position(|edit| {
                edit.path
                    .replace('\\', "/")
                    .ends_with("feature/build.gradle.kts")
            })
            .unwrap();
        studio.agp_upgrade_selected[feature_index] = false;
        fs::write(
            &app_file,
            "plugins {\n    id(\"com.android.application\") version \"8.3.0\"\n}\n",
        )
        .unwrap();

        studio.apply_agp_upgrade().unwrap();

        let upgraded = fs::read_to_string(&root_file).unwrap();
        assert!(upgraded.contains("8.7.0"), "{upgraded}");
        let app = fs::read_to_string(&app_file).unwrap();
        assert!(
            app.contains("8.3.0"),
            "stale edit must be skipped: {app}"
        );
        let feature = fs::read_to_string(&feature_file).unwrap();
        assert!(
            feature.contains("8.2.0"),
            "deselected edit must stay: {feature}"
        );
        match &studio.banner {
            Some(Banner::Info(message)) => {
                assert!(message.contains("still outdated"), "{message}");
                assert!(message.contains("2 AGP declaration"), "{message}");
            }
            other => panic!("expected info banner, got {other:?}"),
        }

        let _ = fs::remove_dir_all(&root);
    }

    #[test]
    fn gradle_jdk_selection_persists_and_clears_the_pin() {
        let root = scratch("gradle-jdk");
        let properties = root.join("gradle.properties");
        fs::write(&properties, "org.gradle.java.home=C:\\Java\\jdk-17\n").unwrap();
        let env_jdk = r"C:\Java\jdk-21";

        let mut studio = studio_for(&root);
        studio.open_gradle_jdk_with_env(Some(env_jdk));

        // Two candidates: the pinned JDK (current) and JAVA_HOME.
        assert_eq!(studio.gradle_jdk_options.len(), 2);
        assert!(studio.gradle_jdk_options[0].current);
        let second = studio.gradle_jdk_options[1].path.clone();
        assert_eq!(second, env_jdk);

        // Choosing the second one persists the pin and names it.
        let status = studio
            .apply_gradle_jdk_choice(&second, Some(env_jdk))
            .unwrap();
        assert!(status.contains(env_jdk), "{status}");
        assert!(status.contains("gradle.properties"), "{status}");
        let persisted = fs::read_to_string(&properties).unwrap();
        assert!(
            persisted.contains(r"org.gradle.java.home=C:\Java\jdk-21"),
            "{persisted}"
        );
        assert_eq!(
            studio.gradle_jdk_choice.as_ref().map(|choice| choice.path.as_str()),
            Some(env_jdk)
        );

        // Clearing the choice removes the pin; JAVA_HOME takes over.
        let cleared = studio.apply_gradle_jdk_choice("", Some(env_jdk)).unwrap();
        assert!(cleared.contains("JAVA_HOME"), "{cleared}");
        assert!(cleared.contains(env_jdk), "{cleared}");
        let persisted = fs::read_to_string(&properties).unwrap();
        assert!(!persisted.contains("org.gradle.java.home"), "{persisted}");
        assert_eq!(
            studio.gradle_jdk_choice.as_ref().map(|choice| choice.source.as_str()),
            Some("JAVA_HOME")
        );

        let _ = fs::remove_dir_all(&root);
    }

    #[cfg(windows)]
    fn spawn_sleeper() -> Child {
        let mut command = Command::new("cmd.exe");
        command.args(["/C", "ping", "-n", "30", "127.0.0.1"]);
        crate::processext::hide_window(&mut command);
        command
            .stdin(Stdio::null())
            .stdout(Stdio::null())
            .stderr(Stdio::null())
            .spawn()
            .expect("spawn sleeper")
    }

    #[cfg(windows)]
    fn process_alive(pid: u32) -> bool {
        let mut command = Command::new("tasklist");
        command.args(["/FI", &format!("PID eq {pid}"), "/NH"]);
        crate::processext::hide_window(&mut command);
        let output = command.output().expect("tasklist");
        String::from_utf8_lossy(&output.stdout).contains(&pid.to_string())
    }

    #[cfg(windows)]
    #[test]
    fn closing_a_project_stops_a_running_build() {
        let root = scratch("close-cancels-run");
        let mut studio = studio_for(&root);
        let (_tx, rx) = channel();
        let child = spawn_sleeper();
        let pid = child.id();
        studio.run = Some(Run {
            task: ":app:assembleDebug".to_string(),
            phase: RunPhase::Running,
            exit_code: None,
            log: LogBuffer::new(),
            started: Some(std::time::Instant::now()),
            child: Some(child),
            pid,
            rx,
        });

        studio.request_close_project();
        assert!(studio.project.is_none(), "the project should close");
        assert!(studio.run.is_none(), "the run handle should be dropped");
        assert!(
            !process_alive(pid),
            "build process {pid} survived closing its project"
        );

        let _ = fs::remove_dir_all(&root);
    }

    #[cfg(windows)]
    #[test]
    fn cancel_stops_only_the_build_process_tree() {
        let (_tx, rx) = channel();
        let child = spawn_sleeper();
        let pid = child.id();
        let mut unrelated = spawn_sleeper();
        let unrelated_pid = unrelated.id();
        assert!(process_alive(pid));
        assert!(process_alive(unrelated_pid));

        let mut run = Run {
            task: ":app:assembleDebug".to_string(),
            phase: RunPhase::Running,
            exit_code: None,
            log: LogBuffer::new(),
            started: Some(std::time::Instant::now()),
            child: Some(child),
            pid,
            rx,
        };
        run.cancel();

        assert_eq!(run.phase, RunPhase::Cancelled);
        assert!(run.child.is_none());
        assert!(
            !process_alive(pid),
            "build process {pid} survived cancellation"
        );
        assert!(
            process_alive(unrelated_pid),
            "unrelated process {unrelated_pid} was killed"
        );
        assert!(run.log.text().contains("run cancelled"));

        // Clean up the unrelated process.
        let mut command = Command::new("taskkill");
        command.args(["/PID", &unrelated_pid.to_string(), "/T", "/F"]);
        crate::processext::hide_window(&mut command);
        let _ = command.output();
        let _ = unrelated.wait();
    }

    #[test]
    fn res_rename_is_kind_aware_and_writes_through_buffers() {
        let root = scratch("res-rename-kind");
        let values = root.join("app/src/main/res/values");
        fs::create_dir_all(&values).unwrap();
        let strings = values.join("strings.xml");
        fs::write(
            &strings,
            "<resources>\n    <string name=\"title\">Hello</string>\n</resources>\n",
        )
        .unwrap();
        let colors = values.join("colors.xml");
        fs::write(
            &colors,
            "<resources>\n    <color name=\"title\">#fff</color>\n</resources>\n",
        )
        .unwrap();
        let layout = root.join("app/src/main/res/layout/main.xml");
        fs::create_dir_all(layout.parent().unwrap()).unwrap();
        fs::write(&layout, "<TextView android:text=\"@string/title\" />\n").unwrap();
        let kotlin = root.join("app/src/main/java/demo/Main.kt");
        fs::create_dir_all(kotlin.parent().unwrap()).unwrap();
        fs::write(&kotlin, "val label = R.string.title\n").unwrap();

        let mut studio = studio_for(&root);
        // Keep the code file open so the write goes through its buffer.
        studio.request_file(&kotlin);
        studio.res_rename_kind = "string".to_string();
        studio.res_rename_old = "title".to_string();
        studio.res_rename_new = "headline".to_string();
        studio.preview_res_rename();

        assert!(
            studio
                .res_rename_refs
                .iter()
                .all(|reference| !reference.path.contains("colors.xml")),
            "{:?}",
            studio.res_rename_refs
        );
        assert!(
            studio
                .res_rename_plan
                .iter()
                .all(|edit| !edit.path.contains("colors.xml")),
            "{:?}",
            studio.res_rename_plan
        );

        studio.apply_res_rename().unwrap();

        let renamed = fs::read_to_string(&strings).unwrap();
        assert!(renamed.contains("name=\"headline\""), "{renamed}");
        assert!(!renamed.contains("name=\"title\""), "{renamed}");
        // The same-named color in another values file is untouched.
        let color = fs::read_to_string(&colors).unwrap();
        assert!(color.contains("<color name=\"title\">"), "{color}");
        let layout = fs::read_to_string(&layout).unwrap();
        assert!(layout.contains("@string/headline"), "{layout}");
        // The open Kotlin buffer was edited as one undo step.
        assert!(
            studio.doc().unwrap().text.contains("R.string.headline"),
            "{}",
            studio.doc().unwrap().text
        );
        assert!(studio.doc_mut().unwrap().undo().is_some());
        assert!(studio.doc().unwrap().text.contains("R.string.title"));

        let _ = fs::remove_dir_all(&root);
    }

    #[test]
    fn manifest_merge_prefers_agp_blame_and_falls_back_locally() {
        let root = scratch("merged-manifest-blame");
        let local = root.join("app/src/main/AndroidManifest.xml");
        fs::create_dir_all(local.parent().unwrap()).unwrap();
        fs::write(
            &local,
            "<manifest xmlns:android=\"http://schemas.android.com/apk/res/android\" package=\"com.example.local\">\n    <application android:label=\"FromLocal\" />\n</manifest>\n",
        )
        .unwrap();
        let blame_dir = root.join(
            "build/intermediates/manifest_merge_blame_file/debug/processDebugManifest",
        );
        fs::create_dir_all(&blame_dir).unwrap();
        let blame = blame_dir.join("manifest-merger-blame-debug-report.txt");
        fs::write(
            &blame,
            "\
1<?xml version=\"1.0\" encoding=\"utf-8\"?>
2<manifest xmlns:android=\"http://schemas.android.com/apk/res/android\"
3    package=\"com.example.app\">
4    <application
4-->lib/AndroidManifest.xml:2:5-30
5        android:label=\"FromBlame\"
5-->app/AndroidManifest.xml:3:9-41
6        android:icon=\"@drawable/icon\" />
7</manifest>
",
        )
        .unwrap();

        let mut studio = studio_for(&root);
        studio.apply_sync(crate::sync::ProjectModel {
            gradle: "8.7".to_string(),
            agp: None,
            variants: vec![crate::sync::Variant {
                module_path: ":app".to_string(),
                module_name: "app".to_string(),
                module_dir: root.clone(),
                name: "debug".to_string(),
                build_type: "debug".to_string(),
                flavors: Vec::new(),
                application_id: "com.example.app".to_string(),
                resource_dirs: Vec::new(),
                java_dirs: Vec::new(),
                manifests: vec![local.clone()],
            }],
            library_modules: Vec::new(),
        });

        studio.open_merged_manifest();
        assert!(studio.manifest_merge_open);
        let label = |studio: &Studio| {
            let merged = studio.merged_manifest.as_ref().expect("merged manifest");
            let application = crate::manifestmerge::find(merged, "application")[0];
            application
                .attributes
                .iter()
                .find(|attribute| attribute.name == "android:label")
                .expect("label attribute")
                .clone()
        };
        let from_blame = label(&studio);
        assert_eq!(from_blame.value, "FromBlame");
        assert_eq!(from_blame.origin, "app/AndroidManifest.xml:3:9-41");

        // Without the report the local assembly still works.
        fs::remove_file(&blame).unwrap();
        studio.open_merged_manifest();
        let from_local = label(&studio);
        assert_eq!(from_local.value, "FromLocal");
        assert_eq!(from_local.origin, local.display().to_string());

        let _ = fs::remove_dir_all(&root);
    }

    #[test]
    fn launcher_icon_writes_adaptive_and_every_legacy_density_once() {
        let root = scratch("launcher-icon");
        let res = root.join("app/src/main/res");
        fs::create_dir_all(&res).unwrap();
        let mut studio = studio_for(&root);
        studio.apply_sync(crate::sync::ProjectModel {
            gradle: "8.7".to_string(),
            agp: None,
            variants: vec![crate::sync::Variant {
                module_path: ":app".to_string(),
                module_name: "app".to_string(),
                module_dir: root.clone(),
                name: "debug".to_string(),
                build_type: "debug".to_string(),
                flavors: Vec::new(),
                application_id: "com.example.app".to_string(),
                resource_dirs: vec![res.clone()],
                java_dirs: Vec::new(),
                manifests: Vec::new(),
            }],
            library_modules: Vec::new(),
        });

        studio.open_launcher_icon();
        studio.generate_launcher_icon().unwrap();

        let read = |relative: &str| {
            fs::read_to_string(res.join(relative))
                .unwrap_or_else(|error| panic!("{relative}: {error}"))
        };
        let adaptive = read("mipmap-anydpi-v26/ic_launcher.xml");
        assert!(adaptive.contains("@drawable/ic_launcher_foreground"), "{adaptive}");
        assert!(adaptive.contains("@color/ic_launcher_background"), "{adaptive}");
        read("mipmap-anydpi-v26/ic_launcher_round.xml");
        read("drawable/ic_launcher_foreground.xml");
        let background = read("values/ic_launcher_background.xml");
        assert!(
            background.contains("<color name=\"ic_launcher_background\">#FFFFFF</color>"),
            "{background}"
        );
        for suffix in crate::launchericon::density_suffixes() {
            let legacy = read(&format!("mipmap-{suffix}/ic_launcher.xml"));
            assert!(legacy.contains("<layer-list"), "{suffix}: {legacy}");
            read(&format!("mipmap-{suffix}/ic_launcher_round.xml"));
        }

        // A second run writes nothing and stacks no duplicate declarations.
        let snapshot = |res: &Path| {
            let mut files: Vec<(String, String)> = Vec::new();
            walk_android_files(res, &mut |file| {
                files.push((
                    file.display().to_string(),
                    fs::read_to_string(file).unwrap(),
                ));
            });
            files
        };
        let before = snapshot(&res);
        studio.generate_launcher_icon().unwrap();
        assert_eq!(snapshot(&res), before);
        assert_eq!(
            read("mipmap-anydpi-v26/ic_launcher.xml")
                .matches("<adaptive-icon")
                .count(),
            1
        );
        assert_eq!(
            read("mipmap-mdpi/ic_launcher.xml")
                .matches("<layer-list")
                .count(),
            1
        );
        match &studio.banner {
            Some(Banner::Info(message)) => {
                assert!(message.contains("0 launcher icon"), "{message}")
            }
            other => panic!("expected info banner, got {other:?}"),
        }

        let _ = fs::remove_dir_all(&root);
    }

    #[test]
    fn manifest_permissions_keep_their_origins() {
        let root = scratch("manifest-permissions");
        let app = root.join("app/src/main/AndroidManifest.xml");
        fs::create_dir_all(app.parent().unwrap()).unwrap();
        fs::write(
            &app,
            "<manifest xmlns:android=\"http://schemas.android.com/apk/res/android\">\n    <uses-permission android:name=\"android.permission.CAMERA\" />\n</manifest>\n",
        )
        .unwrap();
        let library = root.join("lib/AndroidManifest.xml");
        fs::create_dir_all(library.parent().unwrap()).unwrap();
        fs::write(
            &library,
            "<manifest xmlns:android=\"http://schemas.android.com/apk/res/android\">\n    <uses-permission android:name=\"android.permission.INTERNET\" />\n</manifest>\n",
        )
        .unwrap();
        let blame_dir = root.join(
            "build/intermediates/manifest_merge_blame_file/debug/processDebugManifest",
        );
        fs::create_dir_all(&blame_dir).unwrap();
        fs::write(
            blame_dir.join("manifest-merger-blame-debug-report.txt"),
            "\
1<manifest xmlns:android=\"http://schemas.android.com/apk/res/android\">
2    <uses-permission android:name=\"android.permission.INTERNET\" />
3    <uses-permission android:name=\"android.permission.CAMERA\" />
4    <uses-permission android:name=\"android.permission.RECORD_AUDIO\" />
5</manifest>
",
        )
        .unwrap();

        let mut studio = studio_for(&root);
        studio.apply_sync(crate::sync::ProjectModel {
            gradle: "8.7".to_string(),
            agp: None,
            variants: vec![crate::sync::Variant {
                module_path: ":app".to_string(),
                module_name: "app".to_string(),
                module_dir: root.clone(),
                name: "debug".to_string(),
                build_type: "debug".to_string(),
                flavors: Vec::new(),
                application_id: "com.example.app".to_string(),
                resource_dirs: Vec::new(),
                java_dirs: Vec::new(),
                // The library sorts first: the app must still own CAMERA.
                manifests: vec![library.clone(), app.clone()],
            }],
            library_modules: Vec::new(),
        });
        studio.open_merged_manifest();
        assert!(studio.manifest_merge_open);

        let by_name = |permission: &str| {
            studio
                .manifest_permissions
                .iter()
                .find(|source| source.permission == permission)
                .unwrap_or_else(|| panic!("missing {permission}"))
                .clone()
        };
        let camera = by_name("android.permission.CAMERA");
        assert_eq!(camera.origin, Some(app.display().to_string()));
        assert!(!camera.from_library);
        let internet = by_name("android.permission.INTERNET");
        assert_eq!(internet.origin, Some(library.display().to_string()));
        assert!(internet.from_library);
        let injected = by_name("android.permission.RECORD_AUDIO");
        assert_eq!(injected.origin, None);
        assert!(!injected.from_library);

        let _ = fs::remove_dir_all(&root);
    }

    #[test]
    fn layout_attribute_run_undoes_together_and_keeps_other_edits() {
        let root = scratch("layout-undo-run");
        let file = root.join("activity_main.xml");
        let original = "<LinearLayout android:orientation=\"vertical\">\n  <Button android:text=\"A\" />\n  <Button android:text=\"B\" />\n</LinearLayout>\n";
        fs::write(&file, original).unwrap();

        let mut studio = studio_for(&root);
        studio.request_file(&file);
        studio.refresh_layout_elements();
        // Elements in document order: LinearLayout, Button, Button.
        studio.select_layout_element(1);

        // Typed validation rejects a value outside the enum.
        assert!(studio
            .apply_layout_attribute("android:visibility", "maybe")
            .is_err());

        studio.apply_layout_attribute("android:text", "Save").unwrap();
        studio
            .apply_layout_attribute("android:layout_width", "120dp")
            .unwrap();
        assert_eq!(studio.layout_edit_history.len(), 2);

        // An unrelated edit is not part of the layout history.
        studio.doc_mut().unwrap().text.push_str("<!-- note -->\n");

        assert_eq!(studio.undo_layout_edits(2), 2);
        let text = studio.doc().unwrap().text.clone();
        assert!(text.contains("android:text=\"A\""), "{text}");
        assert!(!text.contains("Save"), "{text}");
        assert!(!text.contains("android:layout_width=\"120dp\""), "{text}");
        assert!(text.contains("<!-- note -->"), "{text}");
        assert_eq!(text, format!("{original}<!-- note -->\n"));
        assert!(studio.layout_edit_history.is_empty());

        // The grouped revert is itself one document undo step.
        assert!(studio.undo());
        let text = studio.doc().unwrap().text.clone();
        assert!(text.contains("Save"), "{text}");
        assert!(text.contains("android:layout_width=\"120dp\""), "{text}");

        let _ = fs::remove_dir_all(&root);
    }

    #[test]
    fn moving_a_layout_element_persists_its_canvas_position() {
        let root = scratch("layout-move");
        let file = root.join("activity_main.xml");
        let original = "<LinearLayout>\n  <Button android:id=\"@+id/ok\" android:layout_marginStart=\"10dp\" android:layout_marginTop=\"20dp\" android:layout_width=\"50dp\" android:layout_height=\"30dp\" />\n</LinearLayout>\n";
        fs::write(&file, original).unwrap();

        let mut studio = studio_for(&root);
        studio.request_file(&file);
        studio.refresh_layout_elements();
        // Elements in document order: LinearLayout, Button.
        studio.select_layout_element(1);

        studio.move_layout_element(5.0, -4.0).expect("moves");
        let text = studio.doc().unwrap().text.clone();
        let (start, _) = char_span(&text, "<Button");
        let moved = crate::layout_editor::load(&text, start).expect("placement persists");
        assert_eq!((moved.x, moved.y), (15.0, 16.0));
        assert_eq!((moved.width, moved.height), (50.0, 30.0));
        assert!(text.contains("android:id=\"@+id/ok\""), "{text}");

        // A drag past the canvas edge parks the element at the origin.
        studio.move_layout_element(-100.0, -100.0).expect("moves");
        let text = studio.doc().unwrap().text.clone();
        let (start, _) = char_span(&text, "<Button");
        let clamped = crate::layout_editor::load(&text, start).unwrap();
        assert_eq!((clamped.x, clamped.y), (0.0, 0.0));

        // The move is one document undo step.
        assert!(studio.undo());
        let text = studio.doc().unwrap().text.clone();
        let (start, _) = char_span(&text, "<Button");
        let undone = crate::layout_editor::load(&text, start).unwrap();
        assert_eq!((undone.x, undone.y), (15.0, 16.0));

        // Without a stored rectangle there is nothing to move.
        let bare = root.join("bare.xml");
        let bare_text = "<LinearLayout>\n  <TextView />\n</LinearLayout>\n";
        fs::write(&bare, bare_text).unwrap();
        studio.request_file(&bare);
        studio.refresh_layout_elements();
        studio.select_layout_element(1);
        assert!(studio.move_layout_element(1.0, 1.0).is_err());
        assert_eq!(studio.doc().unwrap().text, bare_text);

        let _ = fs::remove_dir_all(&root);
    }

    #[test]
    fn assign_id_for_layout_elements_is_collision_free_and_one_undo_step() {
        let root = scratch("layout-assign-id");
        let file = root.join("activity_main.xml");
        fs::write(
            &file,
            "<LinearLayout>\n  <Button android:id=\"@+id/first_button\" android:text=\"A\" />\n  <Button android:text=\"B\" />\n  <Button android:text=\"C\" />\n</LinearLayout>\n",
        )
        .unwrap();

        let mut studio = studio_for(&root);
        studio.request_file(&file);
        studio.refresh_layout_elements();

        // Elements: LinearLayout, first Button (id), second, third.
        studio.select_layout_element(2);
        let first = studio.assign_layout_id().unwrap();
        assert!(crate::xmlattr::valid_id(&first), "{first}");
        assert_eq!(first, "button");
        let text = studio.doc().unwrap().text.clone();
        assert!(text.contains("@+id/first_button"), "{text}");

        // The next same-tag view gets a collision-free suffix.
        studio.select_layout_element(3);
        let second = studio.assign_layout_id().unwrap();
        assert!(crate::xmlattr::valid_id(&second), "{second}");
        assert_ne!(second, first);
        assert_eq!(second, "button_2");
        let text = studio.doc().unwrap().text.clone();
        assert!(text.contains(&format!("@+id/{first}")), "{text}");
        assert!(text.contains(&format!("@+id/{second}")), "{text}");
        assert!(text.contains("@+id/first_button"), "{text}");

        // One undo reverts only the last assignment.
        assert!(studio.undo());
        let text = studio.doc().unwrap().text.clone();
        assert!(!text.contains(&format!("@+id/{second}")), "{text}");
        assert!(text.contains(&format!("@+id/{first}")), "{text}");
        assert!(text.contains("@+id/first_button"), "{text}");

        let _ = fs::remove_dir_all(&root);
    }

    #[test]
    fn margin_side_edits_only_that_side_and_each_is_one_undo_step() {
        let root = scratch("layout-margin-side");
        let file = root.join("activity_main.xml");
        let original = "<LinearLayout>\n  <Button android:layout_margin=\"8dp\" android:layout_marginTop=\"4dp\" android:text=\"A\" />\n</LinearLayout>\n";
        fs::write(&file, original).unwrap();

        let mut studio = studio_for(&root);
        studio.request_file(&file);
        studio.refresh_layout_elements();
        studio.select_layout_element(1);

        studio.set_layout_margin("left", "16dp").unwrap();
        let text = studio.doc().unwrap().text.clone();
        assert!(text.contains("android:layout_margin=\"8dp\""), "{text}");
        assert!(text.contains("android:layout_marginTop=\"4dp\""), "{text}");
        assert!(text.contains("android:layout_marginLeft=\"16dp\""), "{text}");
        assert!(studio.undo());
        assert_eq!(studio.doc().unwrap().text, original);

        // Removing a side keeps the whole margin and the other sides.
        studio.set_layout_margin("left", "16dp").unwrap();
        studio.set_layout_margin("left", "").unwrap();
        let text = studio.doc().unwrap().text.clone();
        assert!(!text.contains("android:layout_marginLeft"), "{text}");
        assert!(text.contains("android:layout_margin=\"8dp\""), "{text}");
        assert!(text.contains("android:layout_marginTop=\"4dp\""), "{text}");
        assert!(studio.undo());
        assert!(
            studio
                .doc()
                .unwrap()
                .text
                .contains("android:layout_marginLeft=\"16dp\"")
        );
        assert!(studio.undo());
        assert_eq!(studio.doc().unwrap().text, original);

        let _ = fs::remove_dir_all(&root);
    }

    #[test]
    fn preview_theme_changes_resolve_through_the_chain() {
        let root = scratch("preview-theme");
        let values = root.join("res/values");
        fs::create_dir_all(&values).unwrap();
        fs::write(
            values.join("colors.xml"),
            "<resources>\n    <color name=\"brand\">#ABCDEF</color>\n</resources>\n",
        )
        .unwrap();
        fs::write(
            values.join("styles.xml"),
            "<resources>\n    <style name=\"Theme.One\">\n        <item name=\"android:windowBackground\">#111111</item>\n    </style>\n    <style name=\"Theme.Two\">\n        <item name=\"android:windowBackground\">#222222</item>\n    </style>\n    <style name=\"Theme.Parent\">\n        <item name=\"colorPrimary\">@color/brand</item>\n    </style>\n    <style name=\"Theme.Chain\" parent=\"Theme.Parent\">\n        <item name=\"android:windowBackground\">?attr/colorPrimary</item>\n    </style>\n    <style name=\"Theme.Widget\" parent=\"Theme.Two\">\n        <item name=\"android:background\">#333333</item>\n    </style>\n</resources>\n",
        )
        .unwrap();

        let mut studio = studio_for(&root);
        studio.preview_theme = "Theme.One".to_string();
        assert_eq!(studio.preview_background(), Some("#111111".to_string()));
        studio.preview_theme = "Theme.Two".to_string();
        assert_eq!(studio.preview_background(), Some("#222222".to_string()));

        // An explicit widget background still wins over the window background.
        let themes = studio.project_themes();
        let colors = studio.project_colors();
        assert_eq!(
            crate::previewtheme::resolve_full(
                &themes,
                "Theme.Widget",
                "TextView",
                "background",
                &colors
            ),
            ("#333333".to_string(), "theme".to_string())
        );

        // ?attr/colorPrimary follows the parent chain to the color resource.
        studio.preview_theme = "Theme.Chain".to_string();
        assert_eq!(studio.preview_background(), Some("#ABCDEF".to_string()));

        // compose_config shows the theme-derived background too.
        studio.compose_targets.push(crate::composepreview::PreviewTarget {
            function: "Home".to_string(),
            path: root.join("Home.kt").display().to_string(),
            line: 1,
            annotation: crate::composepreview::PreviewAnnotation {
                name: "@Preview".to_string(),
                params: vec![
                    ("theme".to_string(), "\"Theme.Two\"".to_string()),
                    ("showBackground".to_string(), "true".to_string()),
                ],
            },
        });
        studio.select_compose_target(0);
        assert_eq!(studio.compose_theme_background.as_deref(), Some("#222222"));
        assert!(
            studio
                .compose_config(0)
                .iter()
                .any(|line| line == "background: #222222"),
            "{:?}",
            studio.compose_config(0)
        );

        let _ = fs::remove_dir_all(&root);
    }

    #[test]
    fn render_failures_include_preview_inflation_of_the_open_layout() {
        let root = scratch("render-inflate");
        let source_dir = root.join("app/src/main/java/com/demo");
        fs::create_dir_all(&source_dir).unwrap();
        fs::write(source_dir.join("Custom.kt"), "package com.demo\n\nclass Custom\n").unwrap();
        let layout = root.join("activity_main.xml");
        let xml = "<LinearLayout>\n    <Button />\n    <com.demo.Custom />\n    <com.demo.Missing />\n    <com.airbnb.lottie.LottieAnimationView />\n</LinearLayout>\n";
        fs::write(&layout, xml).unwrap();

        let mut studio = studio_for(&root);
        studio.request_file(&layout);
        studio.open_render_failures();

        let failures = studio.render_failures.clone();
        assert_eq!(failures.len(), 1, "{failures:?}");
        assert_eq!(failures[0].class.as_deref(), Some("com.demo.Missing"));
        assert_eq!(failures[0].line, Some(4));
        assert!(studio.render_failures_open);

        let _ = fs::remove_dir_all(&root);
    }

    #[test]
    fn render_failure_resource_jumps_or_reports_missing() {
        let root = scratch("render-failure-resource");
        let res = root.join("res");
        fs::create_dir_all(res.join("values")).unwrap();
        fs::write(
            res.join("values/strings.xml"),
            "<resources>\n    <string name=\"app_name\">App</string>\n</resources>\n",
        )
        .unwrap();
        let layout = root.join("layout.xml");
        fs::write(&layout, "<TextView />\n").unwrap();

        let mut studio = studio_for(&root);
        studio.apply_sync(crate::sync::ProjectModel {
            gradle: "8.7".to_string(),
            agp: None,
            variants: vec![crate::sync::Variant {
                module_path: ":app".to_string(),
                module_name: "app".to_string(),
                module_dir: root.clone(),
                name: "debug".to_string(),
                build_type: "debug".to_string(),
                flavors: Vec::new(),
                application_id: "com.example.app".to_string(),
                resource_dirs: vec![res.clone()],
                java_dirs: Vec::new(),
                manifests: Vec::new(),
            }],
            library_modules: Vec::new(),
        });
        studio.request_file(&layout);

        // A chained failure naming a missing string, then a resolvable one.
        let log_text = "\
Binary XML file line #4: java.lang.RuntimeException
Caused by: android.content.res.Resources$NotFoundException: Couldn't resolve resource @string/missing_title
Binary XML file line #5: Couldn't resolve resource @string/app_name
";
        let (_tx, rx) = channel();
        let mut log = LogBuffer::new();
        for line in log_text.lines() {
            log.push(line.to_string());
        }
        studio.run = Some(Run {
            task: ":app:assembleDebug".to_string(),
            phase: RunPhase::Running,
            exit_code: None,
            log,
            started: None,
            child: None,
            pid: 0,
            rx,
        });
        studio.open_render_failures();
        assert_eq!(studio.render_failures.len(), 2);

        // The chained, unresolved reference is reported and changes nothing.
        let unchanged = studio.doc().unwrap().text.clone();
        let error = studio.open_render_failure(0).unwrap_err();
        assert!(error.contains("@string/missing_title"), "{error}");
        match &studio.banner {
            Some(Banner::Error(message)) => {
                assert!(message.contains("@string/missing_title"), "{message}")
            }
            other => panic!("expected error banner, got {other:?}"),
        }
        assert_eq!(studio.doc().unwrap().text, unchanged);

        // The resolvable one opens strings.xml at the declaration line.
        studio.open_render_failure(1).unwrap();
        assert!(studio.doc().unwrap().path.ends_with("strings.xml"));
        assert_eq!(studio.cursor.0, 2);

        let _ = fs::remove_dir_all(&root);
    }

    #[test]
    fn compose_interact_handles_values_gestures_and_reset() {
        let root = scratch("compose-interact");
        let source = root.join("Home.kt");
        fs::write(
            &source,
            "\
@Composable
fun Home() {
    var checked by remember { mutableStateOf(false) }
    var query by remember { mutableStateOf(\"\") }
}
",
        )
        .unwrap();

        let mut studio = studio_for(&root);
        studio
            .compose_targets
            .push(crate::composepreview::PreviewTarget {
                function: "Home".to_string(),
                path: source.display().to_string(),
                line: 1,
                annotation: crate::composepreview::PreviewAnnotation {
                    name: "@Preview".to_string(),
                    params: Vec::new(),
                },
            });
        studio.select_compose_target(0);
        assert_eq!(studio.compose_recompositions, 0);

        let index = |studio: &Studio, name: &str| {
            studio
                .compose_states
                .iter()
                .position(|state| state.name == name)
                .unwrap()
        };
        let query = index(&studio, "query");
        let checked = index(&studio, "checked");

        // A text value is written once; an equal write is not a recomposition.
        studio.set_compose_state_value(query, "hello");
        assert_eq!(studio.compose_states[query].value, "hello");
        assert_eq!(studio.compose_recompositions, 1);
        studio.set_compose_state_value(query, "hello");
        assert_eq!(studio.compose_recompositions, 1);

        // A click toggles the boolean state.
        studio.toggle_compose_state(checked);
        assert_eq!(studio.compose_states[checked].value, "true");
        assert_eq!(studio.compose_recompositions, 2);

        // Reset restores the pristine baseline and counts its recomposition.
        studio.reset_compose_states();
        assert_eq!(studio.compose_states, studio.compose_states_initial);
        assert_eq!(studio.compose_recompositions, 3);
        assert!(studio
            .compose_states
            .iter()
            .all(|state| state.value == "false" || state.value.is_empty()));

        let _ = fs::remove_dir_all(&root);
    }

    #[test]
    fn multi_preview_expands_custom_annotations_across_files() {
        let root = scratch("multi-preview-project");
        fs::write(
            root.join("Home.kt"),
            "@MyPreviews\n@Composable\nfun Home() {\n}\n",
        )
        .unwrap();
        let definition = root.join("Previews.kt");
        fs::write(
            &definition,
            "@Preview(uiMode = \"normal\")\n@Preview(uiMode = \"night\")\nannotation class MyPreviews\n",
        )
        .unwrap();

        let mut studio = studio_for(&root);
        studio.open_compose_preview();
        let names: Vec<&str> = studio
            .compose_targets
            .iter()
            .map(|target| target.annotation.name.as_str())
            .collect();
        assert_eq!(names, vec!["MyPreviews#1", "MyPreviews#2"]);
        assert!(studio
            .compose_targets
            .iter()
            .all(|target| target.function == "Home"));
        let modes: Vec<&str> = studio
            .compose_targets
            .iter()
            .map(|target| {
                target
                    .annotation
                    .params
                    .iter()
                    .find(|(key, _)| key == "uiMode")
                    .map(|(_, value)| value.as_str())
                    .unwrap()
            })
            .collect();
        assert_eq!(modes, vec!["\"normal\"", "\"night\""]);

        // A missing definition file expands nothing.
        fs::remove_file(&definition).unwrap();
        studio.open_compose_preview();
        assert!(
            studio.compose_targets.is_empty(),
            "{:?}",
            studio.compose_targets
        );

        let _ = fs::remove_dir_all(&root);
    }

    #[test]
    fn multi_preview_expands_a_same_file_definition_with_use_site_params() {
        let root = scratch("multi-preview-same-file");
        let file = root.join("Home.kt");
        fs::write(
            &file,
            "\
@MyPreviews(showBackground = true)
@Composable
fun Home() {
}

@Preview(widthDp = 320)
@Preview(widthDp = 800)
annotation class MyPreviews {
    @Preview(uiMode = \"night\")
}
",
        )
        .unwrap();

        let mut studio = studio_for(&root);
        studio.open_compose_preview();

        // One target per @Preview entry of the same-file definition.
        let names: Vec<&str> = studio
            .compose_targets
            .iter()
            .map(|target| target.annotation.name.as_str())
            .collect();
        assert_eq!(names, vec!["MyPreviews#1", "MyPreviews#2", "MyPreviews#3"]);
        assert!(studio
            .compose_targets
            .iter()
            .all(|target| target.function == "Home"
                && target.path == file.display().to_string()));

        let param = |index: usize, key: &str| {
            studio.compose_targets[index]
                .annotation
                .params
                .iter()
                .find(|(name, _)| name == key)
                .map(|(_, value)| value.as_str())
        };
        // Body and preceding entries stay separate, and the use site merges in.
        assert_eq!(param(0, "widthDp"), Some("320"));
        assert_eq!(param(1, "widthDp"), Some("800"));
        assert_eq!(param(2, "uiMode"), Some("\"night\""));
        assert_eq!(param(2, "widthDp"), None);
        for index in 0..3 {
            assert_eq!(param(index, "showBackground"), Some("true"), "{index}");
        }

        let _ = fs::remove_dir_all(&root);
    }

    #[test]
    fn recomposition_rows_keep_tree_order_and_counters() {
        let root = scratch("recomposition-rows");
        let file = root.join("Screen.kt");
        fs::write(&file, "Header()\nBody()\n").unwrap();
        let mut studio = studio_for(&root);
        studio.request_file(&file);

        let (_tx, rx) = channel();
        let mut log = LogBuffer::new();
        log.push("Header recomposed 3 times, skipped 2".to_string());
        studio.run = Some(Run {
            task: ":app:assembleDebug".to_string(),
            phase: RunPhase::Running,
            exit_code: None,
            log,
            started: None,
            child: None,
            pid: 0,
            rx,
        });

        studio.open_recomposition();
        assert!(studio.recomposition_open);
        // The flat compatibility list still carries the counter.
        assert_eq!(studio.recompositions.len(), 1);
        let names: Vec<&str> = studio
            .recomposition_rows
            .iter()
            .map(|row| row.node.name.as_str())
            .collect();
        assert_eq!(names, vec!["Header", "Body"]);

        let header = &studio.recomposition_rows[0];
        assert_eq!(header.recompositions(), 3);
        assert_eq!(header.skips(), 2);
        assert!(header.skipped());
        assert!(
            header.label().contains("3 recomposed, 2 skipped"),
            "{}",
            header.label()
        );

        let body = &studio.recomposition_rows[1];
        assert_eq!(body.counters, None);
        assert_eq!(body.recompositions(), 0);
        assert_eq!(body.skips(), 0);
        assert!(!body.skipped());
        assert!(body.label().contains("no counters"), "{}", body.label());

        let labels = studio.recomposition_labels();
        assert_eq!(labels.len(), 2);
        assert_eq!(labels[0], header.label());
        assert_eq!(labels[1], body.label());

        let _ = fs::remove_dir_all(&root);
    }

    /// RS-145: Kotlin source is checked as a Compose tree (not as XML), while a
    /// layout file still goes through the element rules.
    #[test]
    fn ui_check_reads_compose_source_as_a_tree() {
        let root = scratch("ui-check");
        let file = root.join("Screen.kt");
        fs::write(
            &file,
            "fun Screen() {\n    Image()\n    Button(modifier = Modifier.clickable { }, onClick = {})\n}\n",
        )
        .unwrap();
        let mut studio = studio_for(&root);
        studio.request_file(&file);

        studio.run_ui_check();

        let rules: Vec<&str> = studio
            .ui_check_issues
            .iter()
            .map(|issue| issue.rule.as_str())
            .collect();
        assert!(rules.contains(&"missing-content-description"), "{rules:?}");
        assert!(rules.contains(&"clickable-without-label"), "{rules:?}");
        assert!(studio.ui_check_open);
        assert!(
            studio.ui_check_summary.contains("error"),
            "{}",
            studio.ui_check_summary
        );

        // A layout file still uses the XML element rules.
        let layout = root.join("activity_main.xml");
        fs::write(&layout, "<ImageView />\n").unwrap();
        studio.request_file(&layout);
        studio.run_ui_check();
        assert!(studio
            .ui_check_issues
            .iter()
            .any(|issue| issue.rule == "missing-content-description"));

        let _ = fs::remove_dir_all(&root);
    }

    /// RS-145: the Compose check runs against the selected preview's surface,
    /// font scale and resolved resources, not a blank default preview.
    #[test]
    fn ui_check_uses_the_selected_preview_resources_and_config() {
        let root = scratch("ui-check-preview");
        let values = root.join("res/values");
        fs::create_dir_all(&values).unwrap();
        fs::write(
            values.join("strings.xml"),
            "<resources>\n    <string name=\"greeting\">Hello</string>\n</resources>\n",
        )
        .unwrap();
        let file = root.join("Screen.kt");
        fs::write(
            &file,
            "@Preview(widthDp = 200, fontScale = 2f)\n@Composable\nfun Home() {\n    Text(stringResource(R.string.greeting), modifier = Modifier.width(300.dp))\n    Text(\"Tiny\", modifier = Modifier.fontSize(10.sp))\n    Text(stringResource(R.string.missing))\n}\n",
        )
        .unwrap();

        let mut studio = studio_for(&root);
        studio.request_file(&file);
        studio.open_compose_preview();
        assert_eq!(studio.compose_targets.len(), 1);
        studio.select_compose_target(0);
        studio.run_ui_check();

        let rules: Vec<&str> = studio
            .ui_check_issues
            .iter()
            .map(|issue| issue.rule.as_str())
            .collect();
        // 300dp does not fit the 200dp-wide preview of the target.
        assert!(rules.contains(&"widget-too-large"), "{rules:?}");
        // 10sp at the target's 2.0 font scale is readable.
        assert!(!rules.contains(&"small-text"), "{rules:?}");
        // The project string resolves; the unknown reference is reported.
        let missing: Vec<&str> = studio
            .ui_check_issues
            .iter()
            .filter(|issue| issue.rule == "missing-resource")
            .map(|issue| issue.message.as_str())
            .collect();
        assert_eq!(missing.len(), 1, "{missing:?}");
        assert!(missing[0].contains("missing"), "{missing:?}");

        let _ = fs::remove_dir_all(&root);
    }

    /// RS-168: a loaded route is paced on the emulator and each fix is
    /// confirmed from the guest location, not just copied as commands.
    #[cfg(windows)]
    #[test]
    fn location_replay_schedules_and_checks_guest_fixes() {
        let root = scratch("location-replay");
        // Stand-in adb: emulator commands succeed, the location dump echoes
        // whatever the test last wrote as the guest report.
        let adb = root.join("adb.bat");
        fs::write(
            &adb,
            "@echo off\r\necho %* | findstr /C:\"dumpsys location\" >nul\r\nif %errorlevel%==0 (\r\n  type \"%~dp0reported.txt\"\r\n) else (\r\n  echo OK\r\n)\r\nexit /b 0\r\n",
        )
        .unwrap();
        let reported = root.join("reported.txt");
        let mut studio = studio_for(&root);
        studio.sdk_location = Some(crate::sdk::SdkLocation {
            root: root.clone(),
            adb: Some(adb),
            emulator: None,
            avdmanager: None,
            sdkmanager: None,
        });
        studio.selected_device = Some("emulator-5554".to_string());
        studio.location_route_text = "<trkpt lat=\"10.0\" lon=\"20.0\"></trkpt>\n<trkpt lat=\"10.0001\" lon=\"20.0\"></trkpt>\n".to_string();
        studio.load_location_route();
        assert_eq!(studio.location_route_points.len(), 2);

        // No replay is running yet.
        assert!(matches!(
            studio.step_location_replay(0),
            crate::locationroute::Step::Failed { .. }
        ));

        studio.start_location_replay(1.0).expect("starts");
        match studio.step_location_replay(0) {
            crate::locationroute::Step::Sent { command, .. } => {
                assert!(command.contains("emu geo fix 20.000000 10.000000"), "{command}")
            }
            other => panic!("expected a sent fix, got {other:?}"),
        }

        // The guest confirms the first fix; the second is not due yet.
        fs::write(&reported, "Location[gps 10.0,20.0 hAcc=1]").unwrap();
        assert_eq!(
            studio.step_location_replay(0),
            crate::locationroute::Step::Applied {
                point: crate::locationroute::GeoPoint { lat: 10.0, lon: 20.0 }
            }
        );
        assert!(matches!(
            studio.step_location_replay(0),
            crate::locationroute::Step::Waiting { next_at_ms: Some(_) }
        ));

        // After the leg time the second fix is sent and confirmed.
        match studio.step_location_replay(60_000) {
            crate::locationroute::Step::Sent { .. } => {}
            other => panic!("expected the second fix, got {other:?}"),
        }
        fs::write(&reported, "Location[gps 10.0001,20.0 hAcc=1]").unwrap();
        assert!(matches!(
            studio.step_location_replay(60_000),
            crate::locationroute::Step::Applied { .. }
        ));
        assert_eq!(
            studio.step_location_replay(60_000),
            crate::locationroute::Step::Done {
                applied: 2,
                total: 2
            }
        );

        // A route is required before a replay starts.
        studio.location_route_points.clear();
        assert!(studio.start_location_replay(1.0).is_err());

        let _ = fs::remove_dir_all(&root);
    }

    /// RS-148: the preview run plan names the assemble task, the install and
    /// the launch of the selected composable on the chosen device.
    #[test]
    fn plan_preview_run_builds_the_assemble_install_launch_plan() {
        let root = scratch("preview-run");
        let source = root.join("Home.kt");
        fs::write(&source, "@Preview\n@Composable\nfun Home() {\n}\n").unwrap();
        let mut studio = studio_for(&root);
        studio.apply_sync(crate::sync::ProjectModel {
            gradle: "8.7".to_string(),
            agp: None,
            variants: vec![crate::sync::Variant {
                module_path: ":app".to_string(),
                module_name: "app".to_string(),
                module_dir: root.clone(),
                name: "debug".to_string(),
                build_type: "debug".to_string(),
                flavors: Vec::new(),
                application_id: "com.example.app".to_string(),
                resource_dirs: Vec::new(),
                java_dirs: Vec::new(),
                manifests: Vec::new(),
            }],
            library_modules: Vec::new(),
        });
        studio.compose_targets.push(crate::composepreview::PreviewTarget {
            function: "Home".to_string(),
            path: source.display().to_string(),
            line: 1,
            annotation: crate::composepreview::PreviewAnnotation {
                name: "@Preview".to_string(),
                params: Vec::new(),
            },
        });
        studio.selected_device = Some("emulator-5554".to_string());

        studio.plan_preview_run(0);

        assert!(studio.preview_run_open);
        let plan = studio.preview_run_plan.clone().expect("plan");
        assert_eq!(plan.task, ":app:assembleDebug");
        assert!(
            plan.steps[0].contains("assembleDebug"),
            "{:?}",
            plan.steps
        );
        assert!(
            plan.steps[1].contains("adb -s emulator-5554 install"),
            "{:?}",
            plan.steps
        );
        assert!(plan.steps[2].contains("am start"), "{:?}", plan.steps);
        assert!(
            plan.steps[2].contains("com.example.app"),
            "{:?}",
            plan.steps
        );
        assert!(
            plan.steps[2].contains("composable Home"),
            "{:?}",
            plan.steps
        );
        crate::runpreview::validate(&plan).unwrap();

        let _ = fs::remove_dir_all(&root);
    }

    #[test]
    fn preview_param_cases_are_the_cartesian_product() {
        let root = scratch("preview-params");
        let home = root.join("Home.kt");
        fs::write(
            &home,
            "@Preview\n@Composable\nfun Home(\n    @PreviewParameter(FooProvider::class) foo: String,\n    @PreviewParameter(provider = BarProvider::class, limit = 2) bar: Int,\n) {\n}\n",
        )
        .unwrap();
        // Providers live in another file, like a real project.
        fs::write(
            root.join("Providers.kt"),
            "class FooProvider : PreviewParameterProvider<String> {\n    override val values = sequenceOf(\"a\", \"b\")\n}\nclass BarProvider : PreviewParameterProvider<Int> {\n    override val values = sequenceOf(1, 2, 3)\n}\n",
        )
        .unwrap();

        let mut studio = studio_for(&root);
        studio
            .compose_targets
            .push(crate::composepreview::PreviewTarget {
                function: "Home".to_string(),
                path: home.display().to_string(),
                line: 1,
                annotation: crate::composepreview::PreviewAnnotation {
                    name: "@Preview".to_string(),
                    params: Vec::new(),
                },
            });
        studio.select_compose_target(0);

        // 2 x 2: the second provider is cut to two samples by limit = 2, and
        // the first annotation varies slowest.
        assert_eq!(studio.compose_cases.len(), 4);
        let labels: Vec<String> = studio
            .compose_cases
            .iter()
            .map(crate::previewparams::case_label)
            .collect();
        assert_eq!(
            labels,
            vec!["\"a\" / 1", "\"a\" / 2", "\"b\" / 1", "\"b\" / 2"]
        );
        // The flat compatibility list mirrors the labels.
        assert_eq!(studio.compose_samples, labels);
        assert_eq!(
            studio.compose_cases[0].samples,
            vec!["\"a\"".to_string(), "1".to_string()]
        );
        assert_eq!(
            studio.compose_cases[3].samples,
            vec!["\"b\"".to_string(), "2".to_string()]
        );
        // The third BarProvider sample never renders.
        assert!(studio
            .compose_cases
            .iter()
            .all(|case| !case.samples.contains(&"3".to_string())));

        let _ = fs::remove_dir_all(&root);
    }

    #[test]
    fn live_edit_plan_is_gated_by_device_and_supported_edits() {
        let root = scratch("live-edit-plan");
        let file = root.join("Screen.kt");
        let original = "@Composable\nfun Screen() {\n    Text(\"A\")\n}\n";
        fs::write(&file, original).unwrap();

        let mut studio = studio_for(&root);
        studio.request_file(&file);
        studio.configs.push(RunConfig {
            label: "app debug".to_string(),
            task: ":app:assembleDebug".to_string(),
            module: ":app".to_string(),
            variant: "debug".to_string(),
            module_dir: root.clone(),
            application_id: "com.example.app".to_string(),
        });
        studio.selected_device = Some("emulator-5554".to_string());

        // A supported body edit plans three commands for the selected serial.
        studio.doc_mut().unwrap().text = original.replace("\"A\"", "\"B\"");
        let patches = studio.live_edit_patches();
        assert_eq!(patches.len(), 1);
        assert_eq!(
            studio.live_edit_commands.len(),
            3,
            "{:?}",
            studio.live_edit_commands
        );
        assert!(studio
            .live_edit_commands
            .iter()
            .all(|command| command.contains("emulator-5554")));
        assert!(studio.live_edit_error.is_none());

        // Deleting a declaration is refused with the reason, no commands.
        studio.doc_mut().unwrap().text = "@Composable\nfun Other() {\n}\n".to_string();
        let patches = studio.live_edit_patches();
        assert!(!patches.is_empty());
        assert!(studio.live_edit_commands.is_empty());
        let reason = studio.live_edit_error.clone().unwrap();
        assert!(reason.contains("declaration"), "{reason}");

        // The explicit apply action refuses without a device.
        studio.selected_device = None;
        let error = studio.apply_live_edit().unwrap_err();
        assert!(error.contains("Select a device"), "{error}");

        let _ = fs::remove_dir_all(&root);
    }

    #[test]
    fn live_edit_apply_runs_the_plan_and_verifies_device_output() {
        let root = scratch("live-edit-apply");
        let mut studio = studio_for(&root);
        studio.selected_device = Some("emulator-5554".to_string());

        // Harmless stand-ins for the planned adb commands: apply_live_edit is
        // the only spawner, and its log/verify loop is what is under test.
        studio.live_edit_commands = vec!["echo pushed".to_string(), "echo redefined".to_string()];
        studio.apply_live_edit().expect("commands run");
        match &studio.banner {
            Some(Banner::Info(message)) => {
                assert!(message.contains("2 command(s) verified"), "{message}")
            }
            other => panic!("expected info banner, got {other:?}"),
        }

        // Device output with a failure marker is not counted as verified.
        studio.live_edit_commands = vec!["echo error: denied".to_string()];
        let error = studio.apply_live_edit().unwrap_err();
        assert!(error.contains("0/1 command(s) verified"), "{error}");

        // Without a stored plan the refusal keeps the planning reason.
        studio.live_edit_commands.clear();
        studio.live_edit_error = Some("changes a declaration".to_string());
        let error = studio.apply_live_edit().unwrap_err();
        assert!(error.contains("changes a declaration"), "{error}");

        let _ = fs::remove_dir_all(&root);
    }

    #[test]
    fn night_preview_target_resolves_night_strings() {
        let root = scratch("night-preview");
        let values = root.join("res/values");
        let night = root.join("res/values-night");
        fs::create_dir_all(&values).unwrap();
        fs::create_dir_all(&night).unwrap();
        fs::write(
            values.join("strings.xml"),
            "<resources>\n    <string name=\"greeting\">Day</string>\n</resources>\n",
        )
        .unwrap();
        fs::write(
            night.join("strings.xml"),
            "<resources>\n    <string name=\"greeting\">Night</string>\n</resources>\n",
        )
        .unwrap();
        fs::write(
            root.join("Home.kt"),
            "@PreviewLightDark(uiMode = \"normal\")\n@Composable\nfun Home() {\n    Text(R.string.greeting)\n}\n",
        )
        .unwrap();

        let mut studio = studio_for(&root);
        studio.open_compose_preview();
        let light = studio
            .compose_targets
            .iter()
            .position(|target| crate::composepreview::ui_mode(&target.annotation) == "normal")
            .unwrap();
        let dark = studio
            .compose_targets
            .iter()
            .position(|target| crate::composepreview::ui_mode(&target.annotation) == "night")
            .unwrap();

        studio.select_compose_target(light);
        let request = studio.compose_render_request.clone().unwrap();
        assert_eq!(request.ui_mode, "normal");
        let value = request
            .resources
            .iter()
            .find(|resource| resource.kind == "string" && resource.name == "greeting")
            .unwrap()
            .value
            .clone();
        assert_eq!(value.as_deref(), Some("Day"));
        assert!(
            studio.compose_strings.iter().any(|line| line == "greeting=Day"),
            "{:?}",
            studio.compose_strings
        );
        assert!(studio
            .compose_config(light)
            .iter()
            .any(|line| line == "ui mode: normal"));

        // The dark half is night even though the use site says "normal".
        studio.select_compose_target(dark);
        let request = studio.compose_render_request.clone().unwrap();
        assert_eq!(request.ui_mode, "night");
        let value = request
            .resources
            .iter()
            .find(|resource| resource.kind == "string" && resource.name == "greeting")
            .unwrap()
            .value
            .clone();
        assert_eq!(value.as_deref(), Some("Night"));
        assert!(
            studio.compose_strings.iter().any(|line| line == "greeting=Night"),
            "{:?}",
            studio.compose_strings
        );
        let config = studio.compose_config(dark);
        assert!(config.iter().any(|line| line == "ui mode: night"), "{config:?}");
        // No showBackground in the annotation: nothing is painted (RS-158).
        assert!(
            config.iter().any(|line| line == "background: hidden"),
            "{config:?}"
        );

        let _ = fs::remove_dir_all(&root);
    }

    #[test]
    fn preview_locale_strings_resolve_with_origin() {
        let root = scratch("preview-locale");
        let values = root.join("res/values");
        let german = root.join("res/values-de");
        fs::create_dir_all(&values).unwrap();
        fs::create_dir_all(&german).unwrap();
        fs::write(
            values.join("strings.xml"),
            "<resources>\n    <string name=\"default_only\">Default</string>\n</resources>\n",
        )
        .unwrap();
        fs::write(
            german.join("strings.xml"),
            "<resources>\n    <string name=\"localized\">Hallo</string>\n</resources>\n",
        )
        .unwrap();
        fs::write(
            root.join("Home.kt"),
            "@Preview(locale = \"de\")\n@Composable\nfun Home() {\n    Text(R.string.localized)\n    Text(R.string.default_only)\n    Text(R.string.missing_key)\n}\n",
        )
        .unwrap();

        let mut studio = studio_for(&root);
        studio.open_compose_preview();
        let index = studio
            .compose_targets
            .iter()
            .position(|target| target.function == "Home")
            .unwrap();
        studio.select_compose_target(index);

        let config = studio.compose_config(index);
        assert!(
            config
                .iter()
                .any(|line| line == "string localized = Hallo (de)"),
            "{config:?}"
        );
        // Present only in the default values: resolved with the default origin.
        assert!(
            config
                .iter()
                .any(|line| line == "string default_only = Default (default)"),
            "{config:?}"
        );
        // No resource defines it: reported as missing, not echoed.
        assert!(
            config
                .iter()
                .any(|line| line == "string missing_key = <missing>"),
            "{config:?}"
        );

        let _ = fs::remove_dir_all(&root);
    }

    #[test]
    fn font_scale_changes_the_estimated_wrapping() {
        let root = scratch("font-scale");
        let sample = "The quick brown fox jumps over the lazy dog";
        fs::write(
            root.join("Home.kt"),
            format!(
                "@Preview(fontScale = 1f)\n@Composable\nfun One() {{\n    Text(\"{sample}\")\n}}\n\n@Preview(fontScale = 2f)\n@Composable\nfun Two() {{\n    Text(\"{sample}\")\n}}\n\n@Preview(fontScale = huge)\n@Composable\nfun Three() {{\n    Text(\"{sample}\")\n}}\n"
            ),
        )
        .unwrap();

        let mut studio = studio_for(&root);
        studio.open_compose_preview();
        let index = |studio: &Studio, value: &str| {
            studio
                .compose_targets
                .iter()
                .position(|target| {
                    target
                        .annotation
                        .params
                        .iter()
                        .any(|(key, raw)| key == "fontScale" && raw == value)
                })
                .unwrap()
        };
        let count = |layout: &str| {
            layout
                .split(':')
                .nth(1)
                .unwrap()
                .split_whitespace()
                .next()
                .unwrap()
                .parse::<usize>()
                .unwrap()
        };

        studio.select_compose_target(index(&studio, "1f"));
        let normal = studio.compose_layout.clone();
        studio.select_compose_target(index(&studio, "2f"));
        let doubled = studio.compose_layout.clone();
        studio.select_compose_target(index(&studio, "huge"));
        let malformed = studio.compose_layout.clone();

        assert_eq!(count(&normal), 1, "{normal}");
        // Twice the font scale on the same width wraps in twice the lines.
        assert_eq!(count(&doubled), 2, "{doubled}");
        assert!(doubled.contains("2.0x"), "{doubled}");
        // A malformed scale behaves like 1.0.
        assert_eq!(count(&malformed), count(&normal), "{malformed} vs {normal}");
        assert!(malformed.contains("1.0x"), "{malformed}");

        // Explicit line breaks are hard breaks, not spaces.
        assert_eq!(
            crate::fontscale::wrapped_lines("alpha beta gamma", 1000.0, 14.0, 1.0).len(),
            1
        );
        assert_eq!(
            crate::fontscale::wrapped_lines("alpha\nbeta\ngamma", 1000.0, 14.0, 1.0).len(),
            3
        );

        let _ = fs::remove_dir_all(&root);
    }

    #[test]
    fn preview_background_honours_flag_and_resolves_colors() {
        let root = scratch("preview-background");
        let values = root.join("res").join("values");
        fs::create_dir_all(&values).unwrap();
        let colors_file = values.join("colors.xml");
        fs::write(
            &colors_file,
            "<resources>\n    <color name=\"brand\">#336699</color>\n</resources>\n",
        )
        .unwrap();
        let file = root.join("Home.kt");
        fs::write(&file, "@Preview\n@Composable\nfun Home() {\n}\n").unwrap();

        let mut studio = studio_for(&root);
        let params = |pairs: &[(&str, &str)]| -> Vec<(String, String)> {
            pairs
                .iter()
                .map(|(key, value)| (key.to_string(), value.to_string()))
                .collect()
        };

        // Flag off: a declared colour paints nothing.
        assert_eq!(
            studio.preview_painted_background(&params(&[
                ("showBackground", "false"),
                ("backgroundColor", "\"#FF0000\""),
            ])),
            None
        );
        // Flag on: @color/brand resolves from the project's values table.
        assert_eq!(
            studio.preview_painted_background(&params(&[
                ("showBackground", "true"),
                ("backgroundColor", "@color/brand"),
            ])),
            Some((0x33, 0x66, 0x99))
        );
        // Unknown reference falls back to the theme background.
        studio.compose_theme_background = Some("#123456".to_string());
        assert_eq!(
            studio.preview_painted_background(&params(&[
                ("showBackground", "true"),
                ("backgroundColor", "@color/missing"),
            ])),
            Some((0x12, 0x34, 0x56))
        );

        // The config line shows the effective colour for the selected target.
        studio
            .compose_targets
            .push(crate::composepreview::PreviewTarget {
                function: "Home".to_string(),
                path: file.display().to_string(),
                line: 1,
                annotation: crate::composepreview::PreviewAnnotation {
                    name: "@Preview".to_string(),
                    params: params(&[
                        ("showBackground", "true"),
                        ("backgroundColor", "@color/brand"),
                    ]),
                },
            });
        studio.select_compose_target(0);
        // select_compose_target re-derives the theme background from @Preview.
        studio.compose_theme_background = None;
        let config = studio.compose_config(0);
        assert!(
            config.iter().any(|line| line == "background: #336699"),
            "{config:?}"
        );

        // An open buffer wins over the values file on disk.
        studio.request_file(&colors_file);
        studio.doc_mut().unwrap().text =
            "<resources>\n    <color name=\"brand\">#112233</color>\n</resources>\n".to_string();
        assert_eq!(
            studio.preview_painted_background(&params(&[
                ("showBackground", "true"),
                ("backgroundColor", "@color/brand"),
            ])),
            Some((0x11, 0x22, 0x33))
        );

        let _ = fs::remove_dir_all(&root);
    }

    #[test]
    fn sdk_install_gates_on_license_and_runs_the_planned_args() {
        let root = scratch("sdk-install");
        let sdk_root = root.join("sdk");
        fs::create_dir_all(sdk_root.join("platform-tools")).unwrap();
        let bin = sdk_root.join("cmdline-tools").join("latest").join("bin");
        fs::create_dir_all(&bin).unwrap();
        let args_file = bin.join("args.txt");
        // Stub sdkmanager: records its arguments, never touches a real SDK.
        fs::write(
            bin.join("sdkmanager.bat"),
            "@echo off\r\necho %* > \"%~dp0args.txt\"\r\n",
        )
        .unwrap();

        let mut studio = studio_for(&root);
        studio.sdk_location = Some(crate::sdk::discover(Some(&sdk_root)).unwrap());
        studio.sdk_install_package = "platforms;android-34".to_string();
        studio.sdk_install_version = Some("34".to_string());
        studio.refresh_sdk_install_plan();

        // No accepted license: the blocker is exposed and nothing spawns.
        let plan = studio.sdk_install_plan.clone().unwrap();
        assert!(!plan.licensed);
        assert!(
            plan.blockers
                .iter()
                .any(|blocker| blocker.contains("license")),
            "{:?}",
            plan.blockers
        );
        assert_eq!(
            plan.args,
            vec!["--install".to_string(), "platforms;android-34".to_string()]
        );
        let error = studio.run_sdk_install().unwrap_err();
        assert!(error.contains("license"), "{error}");
        assert!(
            !args_file.exists(),
            "sdkmanager must not run without a license"
        );

        // The user accepts the license elsewhere; then the plan may run.
        fs::create_dir_all(sdk_root.join("licenses")).unwrap();
        fs::write(sdk_root.join("licenses/android-sdk-license"), "").unwrap();
        studio.refresh_sdk_install_plan();
        let plan = studio.sdk_install_plan.clone().unwrap();
        assert!(plan.licensed);
        assert!(plan.disk_ok);
        assert!(plan.blockers.is_empty(), "{:?}", plan.blockers);
        studio.run_sdk_install().unwrap();
        let args = fs::read_to_string(&args_file).unwrap();
        assert!(args.contains("--install"), "{args}");
        assert!(args.contains("platforms;android-34"), "{args}");

        let _ = fs::remove_dir_all(&root);
    }

    /// RS-161: refreshing the Device Manager discovers the SDK and re-plans the
    /// install, so an unaccepted license blocks first and disappears once the
    /// license file exists; a non-SDK directory is reported, not accepted.
    #[test]
    fn refresh_device_manager_discovers_sdk_and_replans_the_install() {
        let root = scratch("device-manager");
        let sdk_root = root.join("sdk");
        fs::create_dir_all(sdk_root.join("platform-tools")).unwrap();
        let bin = sdk_root.join("cmdline-tools").join("latest").join("bin");
        fs::create_dir_all(&bin).unwrap();
        fs::write(bin.join("sdkmanager.bat"), "@echo off\r\n").unwrap();

        let mut studio = studio_for(&root);
        studio.sdk_install_package = "platforms;android-34".to_string();
        studio.refresh_device_manager_from(Some(&sdk_root));
        assert!(studio.sdk_error.is_none(), "{:?}", studio.sdk_error);
        assert_eq!(studio.sdk_location.as_ref().unwrap().root, sdk_root);
        let plan = studio.sdk_install_plan.clone().expect("install plan");
        assert!(
            plan.blockers.iter().any(|blocker| blocker.contains("license")),
            "{:?}",
            plan.blockers
        );

        // The user accepts the license elsewhere; the same refresh re-plans it.
        fs::create_dir_all(sdk_root.join("licenses")).unwrap();
        fs::write(sdk_root.join("licenses/android-sdk-license"), "").unwrap();
        studio.refresh_device_manager_from(Some(&sdk_root));
        let plan = studio.sdk_install_plan.clone().expect("install plan");
        assert!(plan.blockers.is_empty(), "{:?}", plan.blockers);
        assert!(plan.args.contains(&"--install".to_string()), "{:?}", plan.args);

        // A directory that is not an SDK is reported instead of being used.
        let bogus = root.join("not-an-sdk");
        fs::create_dir_all(&bogus).unwrap();
        studio.refresh_device_manager_from(Some(&bogus));
        assert!(studio.sdk_location.is_none());
        assert!(studio.sdk_error.is_some());
        assert!(studio.sdk_install_plan.is_none());

        let _ = fs::remove_dir_all(&root);
    }

    #[test]
    fn mirror_input_maps_click_and_drag_to_the_selected_serial() {
        let root = scratch("mirror-input");
        let mut studio = studio_for(&root);
        studio.selected_device = Some("emulator-5554".to_string());
        studio.mirror_view = (200.0, 400.0);
        studio.mirror_device = (1080, 1920);

        // A click inside the view maps 1:2 onto the device screen.
        assert_eq!(
            studio.mirror_command((100.0, 200.0), MirrorPointerPhase::Down).as_deref(),
            Some("adb -s emulator-5554 shell input motionevent DOWN 540 960")
        );
        // Releasing at the same point is a tap, not a swipe.
        assert_eq!(
            studio.mirror_command((100.0, 200.0), MirrorPointerPhase::Up).as_deref(),
            Some("adb -s emulator-5554 shell input tap 540 960")
        );

        // A degenerate view has nothing to map.
        studio.mirror_view = (0.0, 0.0);
        assert_eq!(
            studio.mirror_command((10.0, 10.0), MirrorPointerPhase::Down),
            None
        );
        studio.mirror_view = (200.0, 400.0);

        // A finished drag becomes one swipe from the down point to the up point.
        studio.mirror_command((10.0, 10.0), MirrorPointerPhase::Down);
        let swipe = studio
            .mirror_command((100.0, 200.0), MirrorPointerPhase::Up)
            .unwrap();
        assert!(
            swipe.starts_with("adb -s emulator-5554 shell input swipe 54 48 540 960 "),
            "{swipe}"
        );

        // Without a selected serial nothing is built, so nothing can be sent.
        studio.selected_device = None;
        let error = studio
            .forward_mirror_input((100.0, 200.0), MirrorPointerPhase::Down)
            .unwrap_err();
        assert!(error.contains("serial"), "{error}");

        let _ = fs::remove_dir_all(&root);
    }

    #[test]
    fn remote_device_session_requires_sign_in_and_releases_once() {
        let root = scratch("remote-device-session");
        let mut studio = studio_for(&root);

        // No ticket and no session: reserving is refused.
        assert!(studio.reserve_remote_device().is_err());
        assert!(studio.remote_devices.is_empty());

        studio.remote_ticket = "secret-ticket".to_string();
        studio.reserve_remote_device().unwrap();
        let first = studio.remote_devices[0].id.clone();
        // The same request returns the same device, not a duplicate.
        studio.reserve_remote_device().unwrap();
        assert_eq!(studio.remote_devices.len(), 1);
        assert_eq!(studio.remote_devices[0].id, first);
        assert!(studio.remote_session.signed_in());

        // Release gives it back once.
        let command = studio.release_remote_device(0);
        assert!(command.contains(&first), "{command}");
        assert!(studio.remote_devices.is_empty());
        // A second release reports an error instead of returning a command.
        let second = studio.release_remote_device(0);
        assert!(second.is_empty());
        match &studio.banner {
            Some(Banner::Error(message)) => {
                assert!(message.contains("No remote device"), "{message}")
            }
            other => panic!("expected error banner, got {other:?}"),
        }

        // Signing out returns every device the session held.
        studio.reserve_remote_device().unwrap();
        studio.remote_model = "Tablet".to_string();
        studio.reserve_remote_device().unwrap();
        assert_eq!(studio.remote_devices.len(), 2);
        let released = studio.sign_out_remote_device();
        assert_eq!(released.len(), 2);
        assert!(studio.remote_devices.is_empty());
        assert!(!studio.remote_session.signed_in());

        // After sign-out an empty ticket cannot reserve again.
        studio.remote_ticket.clear();
        assert!(studio.reserve_remote_device().is_err());

        let _ = fs::remove_dir_all(&root);
    }

    #[test]
    fn snapshot_action_runs_and_parses_the_console_answer() {
        let root = scratch("snapshot-action");
        let sdk_root = root.join("sdk");
        fs::create_dir_all(sdk_root.join("platform-tools")).unwrap();
        let adb = sdk_root.join("platform-tools").join("adb.bat");
        // Stub adb: records the call, OK for save, KO for load.
        fs::write(
            &adb,
            "@echo off\r\necho %* >> \"%~dp0calls.txt\"\r\necho %* | findstr /C:\" save \" >nul\r\nif errorlevel 1 goto fail\r\necho OK\r\nexit /b 0\r\n:fail\r\necho KO: disk full\r\n",
        )
        .unwrap();

        let mut studio = studio_for(&root);
        studio.sdk_location = Some(crate::sdk::SdkLocation {
            root: sdk_root.clone(),
            adb: Some(adb),
            emulator: None,
            avdmanager: None,
            sdkmanager: None,
        });
        studio.selected_device = Some("emulator-5554".to_string());
        studio.snapshot_name = "quickboot".to_string();

        let saved = studio
            .run_snapshot_action(crate::emulatorsnapshot::SnapshotAction::Save)
            .unwrap();
        assert!(saved.success, "{}", saved.message);
        assert!(saved.message.contains("quickboot saved"), "{}", saved.message);

        let restored = studio
            .run_snapshot_action(crate::emulatorsnapshot::SnapshotAction::Restore)
            .unwrap();
        assert!(!restored.success);
        assert!(restored.message.contains("disk full"), "{}", restored.message);
        assert!(matches!(studio.banner, Some(Banner::Error(_))));
        assert_eq!(
            studio.snapshot_result.as_ref().unwrap().message,
            restored.message
        );

        // A non-emulator serial is refused before adb runs.
        let calls = sdk_root.join("platform-tools").join("calls.txt");
        let before = fs::read_to_string(&calls).unwrap().lines().count();
        studio.selected_device = Some("R58M12345".to_string());
        let error = studio
            .run_snapshot_action(crate::emulatorsnapshot::SnapshotAction::Save)
            .unwrap_err();
        assert!(error.contains("not an emulator"), "{error}");
        let after = fs::read_to_string(&calls).unwrap().lines().count();
        assert_eq!(after, before, "non-emulator must not run adb");

        let _ = fs::remove_dir_all(&root);
    }

    #[test]
    fn foldable_posture_is_applied_only_when_the_guest_confirms() {
        let root = scratch("foldable-posture");
        let sdk_root = root.join("sdk");
        fs::create_dir_all(sdk_root.join("platform-tools")).unwrap();
        let adb = sdk_root.join("platform-tools").join("adb.bat");
        // Stub adb: the guest always reports Half-open's screen size.
        fs::write(
            &adb,
            "@echo off\r\necho %* >> \"%~dp0calls.txt\"\r\necho %* | findstr /C:\"wm size\" >nul\r\nif errorlevel 1 exit /b 0\r\necho Physical size: 832x1200\r\nexit /b 0\r\n",
        )
        .unwrap();

        let mut studio = studio_for(&root);
        studio.sdk_location = Some(crate::sdk::SdkLocation {
            root: sdk_root.clone(),
            adb: Some(adb),
            emulator: None,
            avdmanager: None,
            sdkmanager: None,
        });
        studio.selected_device = Some("emulator-5554".to_string());
        studio.snapshot_avd = "Pixel Fold".to_string();
        studio.posture_name = "Closed".to_string();

        // Half-open's screen matches the guest answer.
        studio.next_posture();
        assert_eq!(studio.posture_name, "Half-open");
        match &studio.banner {
            Some(Banner::Info(message)) => {
                assert!(message.contains("guest confirmed"), "{message}")
            }
            other => panic!("expected info banner, got {other:?}"),
        }

        // Tabletop uses the same hinge angle but a different screen size.
        studio.next_posture();
        assert_eq!(studio.posture_name, "Half-open");
        match &studio.banner {
            Some(Banner::Error(message)) => {
                assert!(message.contains("different screen size"), "{message}")
            }
            other => panic!("expected error banner, got {other:?}"),
        }

        // A phone profile is refused without touching adb.
        let calls = sdk_root.join("platform-tools").join("calls.txt");
        let before = fs::read_to_string(&calls).unwrap().lines().count();
        studio.snapshot_avd = "Pixel 7".to_string();
        studio.next_posture();
        let after = fs::read_to_string(&calls).unwrap().lines().count();
        assert_eq!(after, before);
        match &studio.banner {
            Some(Banner::Error(message)) => assert!(message.contains("hinge"), "{message}"),
            other => panic!("expected error banner, got {other:?}"),
        }

        let _ = fs::remove_dir_all(&root);
    }

    #[test]
    fn avd_create_uses_the_api_abi_filtered_image() {
        let root = scratch("avd-create-filtered");
        let sdk_root = root.join("sdk");
        fs::create_dir_all(sdk_root.join("platform-tools")).unwrap();
        fs::create_dir_all(sdk_root.join("system-images/android-34/google_apis/x86_64")).unwrap();
        fs::create_dir_all(sdk_root.join("system-images/android-34/google_apis/arm64-v8a"))
            .unwrap();

        let mut studio = studio_for(&root);
        studio.avd_home = root.join("avd");
        fs::create_dir_all(&studio.avd_home).unwrap();
        studio.sdk_location = Some(crate::sdk::discover(Some(&sdk_root)).unwrap());
        studio.avd_wizard_profiles =
            crate::avd::parse_hardware_profiles(DEFAULT_HARDWARE_PROFILES);
        studio.avd_wizard_name = "Filtered_AVD".to_string();
        studio.avd_wizard_ram = 2048;
        studio.avd_wizard_cores = 2;
        studio.avd_wizard_api = "34".to_string();
        studio.avd_wizard_abi = "arm64-v8a".to_string();

        studio.load_system_images();
        assert_eq!(studio.avd_wizard_images.len(), 1);
        assert_eq!(studio.avd_wizard_images[0].abi, "arm64-v8a");

        // Do not trigger a real Device Manager refresh in this headless test.
        studio.sdk_location = None;
        studio.create_avd().unwrap();
        let config = fs::read_to_string(studio.avd_home.join("Filtered_AVD.avd/config.ini"))
            .unwrap();
        assert!(config.contains("abi.type=arm64-v8a"), "{config}");
        assert!(config.contains("hw.ramSize=2048"), "{config}");
        assert!(config.contains("hw.cpu.ncore=2"), "{config}");
        assert!(
            config.contains("arm64-v8a"),
            "image path must name the chosen ABI: {config}"
        );
        match &studio.banner {
            Some(Banner::Info(message)) => {
                assert!(message.contains("android-34"), "{message}");
                assert!(message.contains("arm64-v8a"), "{message}");
            }
            other => panic!("expected info banner, got {other:?}"),
        }

        // A filter with no image is an error that writes nothing.
        studio.sdk_location = Some(crate::sdk::discover(Some(&sdk_root)).unwrap());
        studio.avd_wizard_api = "99".to_string();
        studio.avd_wizard_abi.clear();
        studio.load_system_images();
        assert!(studio.avd_wizard_images.is_empty());
        assert!(matches!(studio.banner, Some(Banner::Error(_))));
        studio.sdk_location = None;
        studio.avd_wizard_name = "Other_AVD".to_string();
        let before = fs::read_dir(&studio.avd_home).unwrap().count();
        let error = studio.create_avd().unwrap_err();
        assert!(error.contains("no system image"), "{error}");
        assert_eq!(fs::read_dir(&studio.avd_home).unwrap().count(), before);

        let _ = fs::remove_dir_all(&root);
    }

    #[test]
    fn avd_create_uses_the_selected_image_when_it_matches_the_filters() {
        let root = scratch("avd-create-selected");
        let sdk_root = root.join("sdk");
        fs::create_dir_all(sdk_root.join("platform-tools")).unwrap();
        fs::create_dir_all(sdk_root.join("system-images/android-34/google_apis/x86_64")).unwrap();
        fs::create_dir_all(
            sdk_root.join("system-images/android-34/google_apis_playstore/x86_64"),
        )
        .unwrap();

        let mut studio = studio_for(&root);
        studio.avd_home = root.join("avd");
        fs::create_dir_all(&studio.avd_home).unwrap();
        studio.sdk_location = Some(crate::sdk::discover(Some(&sdk_root)).unwrap());
        studio.avd_wizard_profiles = crate::avd::parse_hardware_profiles(DEFAULT_HARDWARE_PROFILES);
        studio.avd_wizard_name = "Selected_AVD".to_string();
        studio.avd_wizard_ram = 2048;
        studio.avd_wizard_cores = 2;
        studio.avd_wizard_api = "34".to_string();
        studio.avd_wizard_abi = "x86_64".to_string();
        studio.open_avd_wizard();
        assert_eq!(studio.avd_wizard_images.len(), 2);

        // Pick the second matching image; creation must use the selection,
        // not the first match.
        studio.avd_wizard_image = 1;
        assert!(studio.avd_wizard_images[1].variant.contains("playstore"));
        // Do not trigger a real Device Manager refresh in this headless test.
        studio.sdk_location = None;
        studio.create_avd().unwrap();
        let config = fs::read_to_string(studio.avd_home.join("Selected_AVD.avd/config.ini"))
            .unwrap();
        assert!(config.contains("google_apis_playstore"), "{config}");
        match &studio.banner {
            Some(Banner::Info(message)) => {
                assert!(message.contains("google_apis_playstore"), "{message}")
            }
            other => panic!("expected info banner, got {other:?}"),
        }

        // The selection never bypasses the API/ABI filters.
        studio.sdk_location = Some(crate::sdk::discover(Some(&sdk_root)).unwrap());
        studio.open_avd_wizard();
        studio.avd_wizard_image = 1;
        studio.avd_wizard_abi = "arm64-v8a".to_string();
        studio.sdk_location = None;
        studio.avd_wizard_name = "Unfiltered_AVD".to_string();
        let error = studio.create_avd().unwrap_err();
        assert!(error.contains("no system image"), "{error}");
        assert!(!studio.avd_home.join("Unfiltered_AVD.avd").exists());

        let _ = fs::remove_dir_all(&root);
    }

    #[test]
    fn avd_wipe_requires_confirmation_and_a_stopped_emulator() {
        let root = scratch("avd-wipe");
        let mut studio = studio_for(&root);
        studio.avd_home = root.join("avd");
        let avd_dir = studio.avd_home.join("Test_AVD.avd");
        fs::create_dir_all(avd_dir.join("snapshots")).unwrap();
        fs::write(avd_dir.join("config.ini"), "AvdId=Test_AVD\n").unwrap();
        fs::write(avd_dir.join("userdata-qemu.img"), "data").unwrap();
        fs::write(avd_dir.join("cache.img"), "cache").unwrap();
        studio.avd_wipe_name = "Test_AVD".to_string();

        // Wrong typed name: refused before anything is deleted.
        studio.avd_wipe_typed = "Wrong".to_string();
        let error = studio.wipe_avd().unwrap_err();
        assert!(error.contains("Type Test_AVD"), "{error}");
        assert!(avd_dir.join("userdata-qemu.img").exists());

        // A running emulator locks its images: refused.
        studio.avd_wipe_typed = "Test_AVD".to_string();
        studio.device_infos.push(crate::devices::DeviceInfo {
            serial: "emulator-5554".to_string(),
            kind: crate::devices::DeviceKind::Emulator,
            state: crate::devices::DeviceState::Online,
            model: "Pixel Fold".to_string(),
            android_version: "14".to_string(),
            api_level: Some(34),
            avd: Some("Test_AVD".to_string()),
        });
        let error = studio.wipe_avd().unwrap_err();
        assert!(error.contains("Stop the emulator"), "{error}");
        assert!(avd_dir.join("userdata-qemu.img").exists());

        // Confirmed on a stopped device: writable state goes, config stays.
        studio.device_infos.clear();
        studio.wipe_avd().unwrap();
        let outcome = studio.avd_wipe_outcome.clone().unwrap();
        assert_eq!(outcome.removed, 3, "two images and the snapshots dir");
        assert!(outcome.verified);
        assert!(avd_dir.join("config.ini").exists());
        assert!(!avd_dir.join("userdata-qemu.img").exists());
        assert!(!avd_dir.join("snapshots").exists());
        match &studio.banner {
            Some(Banner::Info(message)) => {
                assert!(message.contains("3 file(s) removed"), "{message}");
                assert!(message.contains("verified"), "{message}");
            }
            other => panic!("expected info banner, got {other:?}"),
        }

        let _ = fs::remove_dir_all(&root);
    }

    #[test]
    fn session_record_runs_to_saved_and_retries_unplayable() {
        let root = scratch("session-record");
        let sdk_root = root.join("sdk");
        fs::create_dir_all(sdk_root.join("platform-tools")).unwrap();
        let adb = sdk_root.join("platform-tools").join("adb.bat");
        let bin = adb.parent().unwrap().to_path_buf();
        // Stub adb: on pull, copy a good or bad MP4 to the requested target.
        fs::write(
            &adb,
            "@echo off\r\necho %* >> \"%~dp0calls.txt\"\r\necho %* | findstr /C:\" pull \" >nul\r\nif errorlevel 1 exit /b 0\r\nfor %%a in (%*) do set \"target=%%a\"\r\nif exist \"%~dp0bad.flag\" goto bad\r\ncopy /Y \"%~dp0good.mp4\" \"%target%\" >nul\r\nexit /b 0\r\n:bad\r\ncopy /Y \"%~dp0bad.mp4\" \"%target%\" >nul\r\nexit /b 0\r\n",
        )
        .unwrap();
        fs::write(bin.join("good.mp4"), b"\x00\x00\x00\x18ftypmp42").unwrap();
        fs::write(bin.join("bad.mp4"), b"not-an-mp4").unwrap();

        let mut studio = studio_for(&root);
        studio.record_bitrate = "4M".to_string();

        // No device: refused before adb runs.
        let error = studio.record_device_session().unwrap_err();
        assert!(error.contains("Select a device"), "{error}");
        assert!(!bin.join("calls.txt").exists());

        studio.selected_device = Some("emulator-5554".to_string());
        studio.sdk_location = Some(crate::sdk::SdkLocation {
            root: sdk_root.clone(),
            adb: Some(adb),
            emulator: None,
            avdmanager: None,
            sdkmanager: None,
        });

        // A complete run ends Saved with a playback target.
        studio.record_device_session().unwrap();
        assert_eq!(studio.record_phase, crate::sessionrecord::Phase::Saved);
        let saved = studio.record_saved_path.clone().unwrap();
        assert!(Path::new(&saved).is_file(), "{saved}");
        assert_eq!(
            studio.recording_playback_args().unwrap().last().map(String::as_str),
            Some(saved.as_str())
        );

        // An unplayable pull stays Pulled and is retryable.
        fs::write(bin.join("bad.flag"), "").unwrap();
        let error = studio.record_device_session().unwrap_err();
        assert!(error.contains("playable MP4"), "{error}");
        assert_eq!(studio.record_phase, crate::sessionrecord::Phase::Pulled);
        let pulled = studio
            .record_session
            .as_ref()
            .unwrap()
            .recording
            .local
            .clone();

        // Still bad: the retry is refused and the phase stays Pulled.
        let error = studio.retry_recording_save().unwrap_err();
        assert!(!error.is_empty());
        assert_eq!(studio.record_phase, crate::sessionrecord::Phase::Pulled);

        // A playable file later saves on retry.
        fs::write(&pulled, b"\x00\x00\x00\x18ftypmp42").unwrap();
        studio.retry_recording_save().unwrap();
        assert_eq!(studio.record_phase, crate::sessionrecord::Phase::Saved);
        assert_eq!(studio.record_saved_path.as_deref(), Some(pulled.as_str()));

        let _ = fs::remove_dir_all(&root);
    }

    #[test]
    fn battery_simulation_applies_and_restores_verified() {
        let root = scratch("battery-simulation");
        let sdk_root = root.join("sdk");
        fs::create_dir_all(sdk_root.join("platform-tools")).unwrap();
        let adb = sdk_root.join("platform-tools").join("adb.bat");
        let bin = adb.parent().unwrap().to_path_buf();
        // Stub adb: keeps an override flag and answers dumpsys battery from it.
        fs::write(
            &adb,
            "@echo off\r\necho %* >> \"%~dp0calls.txt\"\r\necho %* | findstr /C:\" set level \" >nul\r\nif not errorlevel 1 goto applied\r\necho %* | findstr /C:\" unplug\" >nul\r\nif not errorlevel 1 goto applied\r\necho %* | findstr /C:\" reset\" >nul\r\nif not errorlevel 1 goto reset\r\necho %* | findstr /C:\" dumpsys battery\" >nul\r\nif errorlevel 1 exit /b 0\r\nif exist \"%~dp0state.flag\" goto shown\r\necho   AC powered: true\r\necho   USB powered: false\r\necho   level: 87\r\nexit /b 0\r\n:shown\r\necho   AC powered: false\r\necho   USB powered: false\r\nif exist \"%~dp0wrong.flag\" goto wrong\r\necho   level: 5\r\nexit /b 0\r\n:wrong\r\necho   level: 4\r\nexit /b 0\r\n:applied\r\necho applied > \"%~dp0state.flag\"\r\nexit /b 0\r\n:reset\r\ndel \"%~dp0state.flag\" >nul 2>nul\r\nexit /b 0\r\n",
        )
        .unwrap();

        let mut studio = studio_for(&root);
        studio.battery_level = 5;

        // No device: refused before adb runs.
        let error = studio.simulate_low_battery().unwrap_err();
        assert!(error.contains("Select a device"), "{error}");
        assert!(!bin.join("calls.txt").exists());

        studio.selected_device = Some("emulator-5554".to_string());
        studio.sdk_location = Some(crate::sdk::SdkLocation {
            root: sdk_root.clone(),
            adb: Some(adb),
            emulator: None,
            avdmanager: None,
            sdkmanager: None,
        });

        // Apply and restore are both verified against the guest dumps.
        studio.simulate_low_battery().unwrap();
        let original = studio.battery_captured.clone().unwrap();
        assert_eq!(original.battery.level, 87);
        assert!(original.battery.ac_powered);
        let calls = fs::read_to_string(bin.join("calls.txt")).unwrap();
        assert!(calls.contains("set level 5"), "{calls}");
        assert!(calls.contains("unplug"), "{calls}");
        assert!(calls.contains("reset"), "{calls}");

        // A wrong applied value fails the check but still triggers the reset.
        fs::write(bin.join("wrong.flag"), "").unwrap();
        let before = calls.lines().count();
        let error = studio.simulate_low_battery().unwrap_err();
        assert!(error.contains("expected 5"), "{error}");
        let calls = fs::read_to_string(bin.join("calls.txt")).unwrap();
        let after: Vec<&str> = calls.lines().skip(before).collect();
        assert!(
            after.iter().any(|line| line.contains("reset")),
            "{after:?}"
        );

        let _ = fs::remove_dir_all(&root);
    }

    /// Studio with one synced app variant, a stub adb and a dummy APK.
    fn batch_studio(root: &Path, adb: &Path, manifest: Option<&Path>) -> Studio {
        let mut studio = studio_for(root);
        studio.apply_sync(crate::sync::ProjectModel {
            gradle: "8.7".to_string(),
            agp: None,
            variants: vec![crate::sync::Variant {
                module_path: ":app".to_string(),
                module_name: "app".to_string(),
                module_dir: root.to_path_buf(),
                name: "debug".to_string(),
                build_type: "debug".to_string(),
                flavors: Vec::new(),
                application_id: "com.example.app".to_string(),
                resource_dirs: Vec::new(),
                java_dirs: Vec::new(),
                manifests: manifest
                    .map(|path| vec![path.to_path_buf()])
                    .unwrap_or_default(),
            }],
            library_modules: Vec::new(),
        });
        studio.sdk_location = Some(crate::sdk::SdkLocation {
            root: root.to_path_buf(),
            adb: Some(adb.to_path_buf()),
            emulator: None,
            avdmanager: None,
            sdkmanager: None,
        });
        studio.selected_device = Some("emulator-5554".to_string());
        let apk = root.join("app.apk");
        fs::write(&apk, "apk").unwrap();
        studio.apk_path = Some(apk);
        studio.device_infos.push(crate::devices::DeviceInfo {
            serial: "emulator-5554".to_string(),
            kind: crate::devices::DeviceKind::Emulator,
            state: crate::devices::DeviceState::Online,
            model: "Pixel".to_string(),
            android_version: "14".to_string(),
            api_level: Some(34),
            avd: Some("Pixel_10a".to_string()),
        });
        studio
    }

    #[test]
    fn multi_device_deploy_reports_each_device() {
        let root = scratch("batch-multi-device");
        let adb = root.join("adb.bat");
        fs::write(
            &adb,
            "@echo off\r\necho %* >> \"%~dp0calls.txt\"\r\nexit /b 0\r\n",
        )
        .unwrap();
        let mut studio = batch_studio(&root, &adb, None);
        studio.device_infos.push(crate::devices::DeviceInfo {
            serial: "emulator-5556".to_string(),
            kind: crate::devices::DeviceKind::Emulator,
            state: crate::devices::DeviceState::Online,
            model: "Pixel".to_string(),
            android_version: "14".to_string(),
            api_level: Some(34),
            avd: Some("Pixel_10a_b".to_string()),
        });

        studio
            .deploy_to_devices(&["emulator-5554".to_string(), "emulator-5556".to_string()])
            .unwrap();
        assert_eq!(studio.multi_device_outcomes.len(), 2);
        assert!(studio
            .multi_device_outcomes
            .iter()
            .all(|outcome| outcome.status == "succeeded"));
        let calls = fs::read_to_string(root.join("calls.txt")).unwrap();
        assert!(calls.contains("-s emulator-5554 install -r"), "{calls}");
        assert!(calls.contains("-s emulator-5556 install -r"), "{calls}");

        let _ = fs::remove_dir_all(&root);
    }

    #[test]
    fn prelaunch_gate_blocks_deploy() {
        let root = scratch("batch-prelaunch");
        let adb = root.join("adb.bat");
        fs::write(&adb, "@echo off\r\nexit /b 0\r\n").unwrap();
        let failing = root.join("failing.bat");
        fs::write(&failing, "@echo off\r\nexit /b 1\r\n").unwrap();
        let passing = root.join("passing.bat");
        fs::write(&passing, "@echo off\r\nexit /b 0\r\n").unwrap();

        let mut studio = batch_studio(&root, &adb, None);
        studio.prelaunch_tasks = vec![crate::prelaunch::BeforeLaunchTask {
            name: "check".to_string(),
            kind: crate::prelaunch::TaskKind::Shell,
            command: vec![failing.to_string_lossy().to_string()],
        }];
        studio.prelaunch_chosen = vec!["check".to_string()];

        // A failed chosen task blocks both the gate and deployment.
        assert!(studio.run_prelaunch_gate().is_err());
        assert!(matches!(
            studio.prelaunch_gate,
            Some(crate::prelaunch::Gate::Blocked { .. })
        ));
        assert!(studio
            .deploy_to_devices(&["emulator-5554".to_string()])
            .is_err());
        assert!(studio.multi_device_outcomes.is_empty());

        studio.prelaunch_tasks[0].command = vec![passing.to_string_lossy().to_string()];
        studio.run_prelaunch_gate().unwrap();
        assert!(matches!(
            studio.prelaunch_gate,
            Some(crate::prelaunch::Gate::Proceed)
        ));

        let _ = fs::remove_dir_all(&root);
    }

    #[test]
    fn launch_activity_executes_the_resolved_component() {
        let root = scratch("batch-launch");
        let adb = root.join("adb.bat");
        fs::write(
            &adb,
            "@echo off\r\necho %* >> \"%~dp0calls.txt\"\r\nexit /b 0\r\n",
        )
        .unwrap();
        let manifest = root.join("AndroidManifest.xml");
        fs::write(
            &manifest,
            "<manifest package=\"com.example.app\"><application><activity android:name=\".MainActivity\" /></application></manifest>\n",
        )
        .unwrap();
        let mut studio = batch_studio(&root, &adb, Some(&manifest));
        studio.launch_activity_name = ".MainActivity".to_string();

        studio.launch_configured_activity().unwrap();
        let plan = studio.launch_plan.clone().unwrap();
        assert_eq!(plan.component, "com.example.app/.MainActivity");
        let calls = fs::read_to_string(root.join("calls.txt")).unwrap();
        assert!(calls.contains("am start -n com.example.app/.MainActivity"), "{calls}");

        // An activity the manifest does not declare is refused.
        studio.launch_activity_name = ".MissingActivity".to_string();
        assert!(studio.launch_configured_activity().is_err());

        let _ = fs::remove_dir_all(&root);
    }

    #[test]
    fn deep_link_delivery_is_verified() {
        let root = scratch("batch-deeplink");
        let adb = root.join("adb.bat");
        fs::write(
            &adb,
            "@echo off\r\necho %* >> \"%~dp0calls.txt\"\r\necho %* | findstr /C:\"dumpsys activity\" >nul\r\nif errorlevel 1 exit /b 0\r\necho mResumedActivity: ActivityRecord{1 u0 com.example.app/.LinkActivity t1}\r\nexit /b 0\r\n",
        )
        .unwrap();
        let manifest = root.join("AndroidManifest.xml");
        fs::write(
            &manifest,
            "<manifest package=\"com.example.app\"><application><activity android:name=\".LinkActivity\"><intent-filter><data android:scheme=\"myapp\" android:host=\"example.com\" /></intent-filter></activity></application></manifest>\n",
        )
        .unwrap();
        let mut studio = batch_studio(&root, &adb, Some(&manifest));
        studio.deep_link_uri = "myapp://example.com/open".to_string();

        studio.deliver_deep_link().unwrap();
        let delivery = studio.deep_link_delivery.clone().unwrap();
        assert_eq!(
            delivery.activity.as_deref(),
            Some("com.example.app.LinkActivity")
        );
        assert_eq!(
            studio.deep_link_check,
            Some(crate::deeplink::DeliveryCheck::Handled)
        );
        let calls = fs::read_to_string(root.join("calls.txt")).unwrap();
        assert!(calls.contains("am start -a android.intent.action.VIEW"), "{calls}");
        assert!(calls.contains("dumpsys activity"), "{calls}");

        let _ = fs::remove_dir_all(&root);
    }

    #[test]
    fn stop_app_force_stops_the_selected_device_only() {
        let root = scratch("stop-app");
        let adb = root.join("adb.bat");
        fs::write(
            &adb,
            "@echo off\r\necho %* >> \"%~dp0calls.txt\"\r\nexit /b 0\r\n",
        )
        .unwrap();
        let mut studio = batch_studio(&root, &adb, None);
        studio.configs = vec![RunConfig {
            label: "app".to_string(),
            task: ":app:assembleDebug".to_string(),
            module: ":app".to_string(),
            variant: "debug".to_string(),
            module_dir: root.clone(),
            application_id: "com.example.app".to_string(),
        }];
        studio.selected_config = 0;

        studio.stop_app().unwrap();
        let calls = fs::read_to_string(root.join("calls.txt")).unwrap();
        assert!(
            calls.contains("-s emulator-5554 shell am force-stop com.example.app"),
            "{calls}"
        );
        assert!(matches!(studio.banner.as_ref(), Some(Banner::Info(_))));

        // Without a selected device nothing is sent.
        studio.selected_device = None;
        let before = calls.clone();
        assert!(studio.stop_app().is_err());
        assert_eq!(fs::read_to_string(root.join("calls.txt")).unwrap(), before);

        let _ = fs::remove_dir_all(&root);
    }

    #[test]
    fn deploy_only_installs_without_launching() {
        let root = scratch("batch-deploy-only");
        let adb = root.join("adb.bat");
        fs::write(
            &adb,
            "@echo off\r\necho %* >> \"%~dp0calls.txt\"\r\necho %* | findstr /C:\"install -r\" >nul\r\nif not errorlevel 1 (\r\n  echo Success\r\n  exit /b 0\r\n)\r\necho %* | findstr /C:\"pm list packages\" >nul\r\nif not errorlevel 1 (\r\n  echo package:com.example.app\r\n  exit /b 0\r\n)\r\nexit /b 0\r\n",
        )
        .unwrap();
        let mut studio = batch_studio(&root, &adb, None);

        studio.deploy_only_to_device().unwrap();
        let deployed = studio.deploy_only_result.clone().unwrap();
        assert_eq!(deployed.package, "com.example.app");
        let calls = fs::read_to_string(root.join("calls.txt")).unwrap();
        assert!(calls.contains("force-stop com.example.app"), "{calls}");
        assert!(calls.contains("install -r"), "{calls}");
        assert!(calls.contains("pm list packages"), "{calls}");
        assert!(calls.contains("pidof com.example.app"), "{calls}");
        assert!(!calls.contains("am start"), "install-only must not launch: {calls}");

        let _ = fs::remove_dir_all(&root);
    }

    /// In-memory JDWP transport: queued replies plus everything sent.
    struct FakeJdwp {
        incoming: std::collections::VecDeque<Vec<u8>>,
        sent: Vec<u8>,
    }

    impl FakeJdwp {
        fn new(chunks: Vec<Vec<u8>>) -> Self {
            Self {
                incoming: chunks.into(),
                sent: Vec::new(),
            }
        }
    }

    impl crate::debugger_client::Transport for FakeJdwp {
        fn send(&mut self, bytes: &[u8]) -> Result<(), String> {
            self.sent.extend_from_slice(bytes);
            Ok(())
        }

        fn recv(&mut self) -> Result<Vec<u8>, String> {
            self.incoming
                .pop_front()
                .ok_or_else(|| "no more data".to_string())
        }
    }

    #[test]
    fn source_mapping_uses_the_fake_jdwp_transport() {
        let root = scratch("dbg-source-map");
        let mut studio = studio_for(&root);

        // A Method.LineTable reply: two entries, the second starting at 5.
        let mut writer = crate::jdwp::Writer::new();
        writer.u8(0).u8(20).u4(2).u8(0).u4(12).u8(5).u4(20);
        let reply = crate::jdwp::encode_reply(1, 0, &writer.into_bytes());
        let mut client = crate::debugger_client::DebuggerClient::new(FakeJdwp::new(vec![reply]));
        let location = crate::debugger_client::Location {
            type_tag: 1,
            class_id: 7,
            method_id: 9,
            index: 6,
        };

        let line = studio.debug_source_line(&mut client, &location).unwrap();
        assert_eq!(line, Some(20), "index 6 belongs to the entry at 5");
        assert_eq!(
            studio
                .debug_source_path("Lcom/example/Main$Inner;", "Main.kt")
                .as_deref(),
            Some("com/example/Main.kt")
        );

        let _ = fs::remove_dir_all(&root);
    }

    #[test]
    fn breakpoint_binds_on_class_prepare() {
        let root = scratch("dbg-bind");
        let file = root.join("Screen.kt");
        fs::write(&file, "fun Screen() {\n}\n").unwrap();
        let mut studio = studio_for(&root);
        studio.request_file(&file);
        studio.toggle_breakpoint_at_line(2);

        let class = crate::debugger::LoadedClass {
            class_id: 42,
            signature: "Lcom/example/Screen;".to_string(),
            source: file.clone(),
            lines: vec![crate::debugger::ExecutableLine {
                method_id: 5,
                index: 0,
                line: 2,
            }],
        };
        let bound = studio.bind_debug_class(&class);
        assert_eq!(bound.len(), 1);
        let breakpoint = studio
            .debug
            .breakpoints
            .iter()
            .find(|breakpoint| breakpoint.line == 2)
            .unwrap();
        assert_eq!(
            breakpoint.state,
            crate::debugger::BreakpointState::Verified { line: 2 }
        );
        assert_eq!(breakpoint.request_id, Some(1));

        // An unrelated class does not bind the same breakpoint again.
        let other = crate::debugger::LoadedClass {
            class_id: 43,
            signature: "Lcom/example/Other;".to_string(),
            source: file,
            lines: vec![crate::debugger::ExecutableLine {
                method_id: 6,
                index: 0,
                line: 2,
            }],
        };
        assert!(studio.bind_debug_class(&other).is_empty());

        let _ = fs::remove_dir_all(&root);
    }

    #[test]
    fn step_keeps_thread_ownership() {
        let root = scratch("dbg-step");
        let mut studio = studio_for(&root);
        studio
            .debug
            .set_state(crate::debugger::SessionState::Running);
        assert!(studio.debug.on_paused(7));

        let command = studio.debug_step(crate::debugger::StepKind::Over).unwrap();
        assert_eq!(studio.debug.paused_thread, Some(7));
        assert!(studio.debug.is_stepping());
        assert_eq!(&command.data[..8], &7u64.to_be_bytes());

        let resume = studio.debug_resume().unwrap();
        assert_eq!(studio.debug.paused_thread, None);
        assert_eq!(&resume.data[..8], &7u64.to_be_bytes());

        let _ = fs::remove_dir_all(&root);
    }

    #[test]
    fn pause_and_resume_follow_the_selected_thread() {
        let root = scratch("dbg-resume");
        let mut studio = studio_for(&root);
        let mut writer = crate::jdwp::Writer::new();
        writer.u4(1).id(101, 8).string("main");
        assert_eq!(studio.load_debug_threads(&writer.into_bytes()), 1);

        let pause = studio.debug_pause().unwrap();
        assert_eq!(&pause.data[..8], &101u64.to_be_bytes());

        studio
            .debug
            .set_state(crate::debugger::SessionState::Running);
        assert!(studio.debug.on_paused(101));
        let resume = studio.debug_resume().unwrap();
        assert_eq!(studio.debug.paused_thread, None);
        assert_eq!(studio.debug.state, crate::debugger::SessionState::Running);
        assert_eq!(&resume.data[..8], &101u64.to_be_bytes());

        let _ = fs::remove_dir_all(&root);
    }

    #[test]
    fn thread_list_selection_and_frames() {
        let root = scratch("dbg-threads");
        let mut studio = studio_for(&root);
        let mut writer = crate::jdwp::Writer::new();
        writer
            .u4(2)
            .id(101, 8)
            .string("main")
            .id(102, 8)
            .string("worker");
        assert_eq!(studio.load_debug_threads(&writer.into_bytes()), 2);

        assert!(studio.select_debug_thread(1));
        assert_eq!(studio.debug.threads[studio.debug.selected_thread].id, 102);
        let request = studio.debug_thread_frames_request().unwrap();
        assert_eq!(&request.data[..8], &102u64.to_be_bytes());

        let mut frames = crate::jdwp::Writer::new();
        frames.u4(2);
        for (frame_id, class_id, method_id) in [(11u64, 21u64, 31u64), (12, 22, 32)] {
            frames
                .id(frame_id, 8)
                .u1(1)
                .id(class_id, 8)
                .id(method_id, 8)
                .u8(0);
        }
        assert_eq!(studio.load_debug_frames(&frames.into_bytes()), 2);
        assert!(studio.select_debug_frame(1));
        assert_eq!(studio.debug.selected_frame, 1);
        assert!(!studio.select_debug_frame(2));

        let _ = fs::remove_dir_all(&root);
    }

    #[test]
    fn coverage_lines_are_kept_for_the_gutter() {
        let root = scratch("coverage-lines");
        let report = root.join("jacoco.xml");
        fs::write(
            &report,
            "<report><package name=\"com/example\"><sourcefile name=\"Main.kt\"><line nr=\"12\" mi=\"0\" ci=\"5\"/><line nr=\"13\" mi=\"3\" ci=\"0\"/></sourcefile></package></report>",
        )
        .unwrap();
        let mut studio = studio_for(&root);
        studio.load_coverage(&report);
        assert!(studio.coverage_xml.is_some());

        let lines = studio.coverage_lines_for("app/src/main/java/com/example/Main.kt");
        assert_eq!(lines.len(), 2);
        assert!(lines[0].is_covered());
        assert!(lines[1].is_missed());
        assert!(studio.coverage_lines_for("Other.kt").is_empty());

        let _ = fs::remove_dir_all(&root);
    }

    #[test]
    fn coverage_gutter_is_bound_to_the_document_revision() {
        let root = scratch("coverage-revision");
        let file = root.join("app/src/main/java/com/example/Main.kt");
        fs::create_dir_all(file.parent().unwrap()).unwrap();
        fs::write(&file, "fun main() {}\n").unwrap();
        let report = root.join("jacoco.xml");
        fs::write(
            &report,
            "<report><package name=\"com/example\"><sourcefile name=\"Main.kt\"><line nr=\"1\" mi=\"0\" ci=\"1\"/></sourcefile></package></report>",
        )
        .unwrap();
        let mut studio = studio_for(&root);
        studio.request_file(&file);
        studio.load_coverage(&report);
        let path = file.display().to_string();
        assert_eq!(studio.coverage_lines_for(&path).len(), 1);

        // One edit advances the revision; the loaded report no longer matches.
        {
            let doc = studio.doc_mut().unwrap();
            let old = doc.text.clone();
            let before = doc.caret_state();
            doc.text.push_str("// edited\n");
            let after = doc.caret_state();
            doc.record_command(&old, before, after);
        }
        assert!(studio.coverage_lines_for(&path).is_empty());

        // Reloading the report binds it to the current revision again.
        studio.load_coverage(&report);
        assert_eq!(studio.coverage_lines_for(&path).len(), 1);

        let _ = fs::remove_dir_all(&root);
    }

    #[test]
    fn template_creation_writes_the_generated_file() {
        let root = scratch("file-template");
        let mut studio = studio_for(&root);
        studio.add_file_template("# name = Screen\nclass ${NAME}Screen {\n    // ${NOTE}\n}\n");
        studio.file_template_name = "Screen".to_string();
        studio.file_template_package = "com.example".to_string();
        studio.file_template_class = "Main".to_string();
        studio.file_template_values = vec![("NOTE".to_string(), "hello".to_string())];

        let created = studio.create_from_template().unwrap();
        let path = PathBuf::from(&created);
        assert!(path.is_file(), "{created}");
        let text = fs::read_to_string(&path).unwrap();
        assert!(text.contains("package com.example"), "{text}");
        assert!(text.contains("class MainScreen"), "{text}");
        assert!(text.contains("// hello"), "{text}");
        // The target is never overwritten.
        assert!(studio.create_from_template().is_err());

        let _ = fs::remove_dir_all(&root);
    }

    #[test]
    fn rebuild_args_rerun_any_task_and_output_is_exposed() {
        let root = scratch("gradle-output");
        let mut studio = studio_for(&root);
        studio.gradle_offline = true;

        // Any task, not only assemble, gets the rerun flag; offline is added
        // once by the runner and the task name is passed separately.
        let args = studio.rebuild_args(":app:testDebugUnitTest");
        assert!(args.contains(&"--rerun-tasks".to_string()), "{args:?}");
        assert!(!args.contains(&"--offline".to_string()), "{args:?}");
        assert!(
            !args.iter().any(|arg| arg == ":app:testDebugUnitTest"),
            "{args:?}"
        );

        studio.gradle_run_output = "> Task :app:testDebugUnitTest\nBUILD SUCCESSFUL\n".to_string();
        assert!(studio.gradle_output().contains("BUILD SUCCESSFUL"));

        let _ = fs::remove_dir_all(&root);
    }

    #[test]
    fn avd_rename_keeps_data_and_refreshes_the_list() {
        let root = scratch("avd-rename");
        let mut studio = studio_for(&root);
        studio.avd_home = root.join("avd");
        let avd_dir = studio.avd_home.join("Old.avd");
        fs::create_dir_all(&avd_dir).unwrap();
        fs::write(avd_dir.join("config.ini"), "AvdId=Old\n").unwrap();
        fs::write(
            studio.avd_home.join("Old.ini"),
            format!("path={}\navd.ini.displayname=Old\n", avd_dir.display()),
        )
        .unwrap();

        studio.rename_avd("Old", "New").unwrap();
        assert!(!studio.avd_home.join("Old.avd").exists());
        assert!(studio.avd_home.join("New.avd").join("config.ini").is_file());
        assert!(studio.avd_home.join("New.ini").is_file());
        assert!(studio.avd_names.contains(&"New".to_string()));
        assert!(!studio.avd_names.contains(&"Old".to_string()));
        let config = fs::read_to_string(studio.avd_home.join("New.avd/config.ini")).unwrap();
        assert!(config.contains("AvdId=New"), "{config}");

        let _ = fs::remove_dir_all(&root);
    }

    #[test]
    fn rotation_is_verified_against_the_guest() {
        let root = scratch("rotation-verified");
        let adb = root.join("adb.bat");
        fs::write(
            &adb,
            "@echo off\r\necho %* >> \"%~dp0calls.txt\"\r\necho %* | findstr /C:\"put system accelerometer_rotation 0\" >nul\r\nif not errorlevel 1 goto pin\r\necho %* | findstr /C:\"put system user_rotation 1\" >nul\r\nif not errorlevel 1 goto setrot\r\necho %* | findstr /C:\"get accelerometer_rotation\" >nul\r\nif not errorlevel 1 goto getaccel\r\necho %* | findstr /C:\"get system user_rotation\" >nul\r\nif not errorlevel 1 goto getrot\r\necho %* | findstr /C:\"dumpsys display\" >nul\r\nif not errorlevel 1 goto bounds\r\nexit /b 0\r\n:pin\r\necho 0 > \"%~dp0accel.txt\"\r\nexit /b 0\r\n:setrot\r\necho 1 > \"%~dp0rot.txt\"\r\nexit /b 0\r\n:getaccel\r\necho 0\r\nexit /b 0\r\n:getrot\r\nif exist \"%~dp0wrong.txt\" goto wrongrot\r\nif exist \"%~dp0rot.txt\" goto showrot\r\necho 0\r\nexit /b 0\r\n:showrot\r\ntype \"%~dp0rot.txt\"\r\nexit /b 0\r\n:wrongrot\r\necho 0\r\nexit /b 0\r\n:bounds\r\nif exist \"%~dp0rot.txt\" goto showbounds\r\necho init=1080x2400\r\nexit /b 0\r\n:showbounds\r\necho init=2400x1080\r\nexit /b 0\r\n",
        )
        .unwrap();

        let mut studio = studio_for(&root);
        studio.sdk_location = Some(crate::sdk::SdkLocation {
            root: root.clone(),
            adb: Some(adb),
            emulator: None,
            avdmanager: None,
            sdkmanager: None,
        });
        studio.selected_device = Some("emulator-5554".to_string());
        studio.rotation_name = "Portrait".to_string();

        studio.apply_rotation().unwrap();
        assert_eq!(studio.rotation_name, "Landscape");
        assert!(studio.rotation_error.is_none());

        // A guest that reports the old rotation is not accepted.
        fs::write(root.join("wrong.txt"), "").unwrap();
        studio.rotation_name = "Portrait".to_string();
        assert!(studio.apply_rotation().is_err());
        assert!(studio.rotation_error.is_some());
        assert_eq!(studio.rotation_name, "Portrait");
        assert!(matches!(studio.banner, Some(Banner::Error(_))));

        let _ = fs::remove_dir_all(&root);
    }

    #[test]
    fn split_install_confirms_the_operation() {
        let root = scratch("split-install");
        let adb = root.join("adb.bat");
        fs::write(
            &adb,
            "@echo off\r\necho %* >> \"%~dp0calls.txt\"\r\necho %* | findstr /C:\"install-multiple\" >nul\r\nif errorlevel 1 exit /b 0\r\nif exist \"%~dp0fail.txt\" goto fail\r\necho Success\r\nexit /b 0\r\n:fail\r\necho Failure [INSTALL_FAILED_TEST_ONLY]\r\nexit /b 0\r\n",
        )
        .unwrap();
        let mut apks = Vec::new();
        for name in [
            "base.apk",
            "config.arm64_v8a.apk",
            "config.xxhdpi.apk",
            "config.en.apk",
        ] {
            let path = root.join(name);
            fs::write(&path, "apk").unwrap();
            apks.push(path.display().to_string());
        }

        let mut studio = studio_for(&root);
        studio.sdk_location = Some(crate::sdk::SdkLocation {
            root: root.clone(),
            adb: Some(adb),
            emulator: None,
            avdmanager: None,
            sdkmanager: None,
        });
        studio.selected_device = Some("emulator-5554".to_string());
        studio.split_abi = "arm64-v8a".to_string();
        studio.split_density = "xxhdpi".to_string();
        studio.split_language = "en".to_string();

        studio.install_split_apks(&apks).unwrap();
        let calls = fs::read_to_string(root.join("calls.txt")).unwrap();
        assert!(calls.contains("install-multiple"), "{calls}");
        for apk in &apks {
            assert!(calls.contains(apk), "missing {apk}: {calls}");
        }

        // A rejected install is surfaced from adb's output.
        fs::write(root.join("fail.txt"), "").unwrap();
        let error = studio.install_split_apks(&apks).unwrap_err();
        assert!(error.contains("INSTALL_FAILED_TEST_ONLY"), "{error}");

        let _ = fs::remove_dir_all(&root);
    }

    #[test]
    fn git_history_entries_keep_files_and_refs() {
        let root = scratch("git-history-entries");
        let mut studio = studio_for(&root);
        let log = "\
commit aaa1111111111111111111111111111111111111 (HEAD -> main, origin/main, tag: v1)
Author: Ada Lovelace <ada@example.com>
Date:   Thu Dec 18 12:00:00 2026 +0530

    Add feature

M\tsrc/Main.kt
A\tsrc/New.kt

commit bbb2222222222222222222222222222222222222
Author: Bob <bob@example.com>
Date:   Wed Dec 17 09:00:00 2026 +0530

    Fix bug

R100\told/Old.kt\tnew/New.kt
";
        studio.load_git_history(log);

        assert_eq!(studio.git_history_entries.len(), 2);
        let first = &studio.git_history_entries[0];
        assert_eq!(first.commit.short, "aaa1111");
        assert_eq!(first.commit.author, "Ada Lovelace");
        assert_eq!(first.commit.message, "Add feature");
        assert_eq!(
            first.refs,
            vec!["main".to_string(), "origin/main".to_string(), "tag: v1".to_string()]
        );
        assert_eq!(first.files.len(), 2);
        assert_eq!(first.files[0].status, "M");
        assert_eq!(first.files[0].path, "src/Main.kt");

        let second = &studio.git_history_entries[1];
        assert_eq!(second.commit.message, "Fix bug");
        assert_eq!(second.files[0].path, "new/New.kt");
        assert!(second.refs.is_empty());

        // The module's filter reads the stored entries.
        let filter = crate::gitlog::Filter {
            author: Some("ada lovelace".to_string()),
            ..Default::default()
        };
        assert_eq!(
            crate::gitlog::filter(&studio.git_history_entries, &filter).len(),
            1
        );

        let _ = fs::remove_dir_all(&root);
    }

    #[test]
    fn checkpoint_restore_previews_conflicts_and_undoes() {
        let root = scratch("checkpoint-restore");
        let a = root.join("A.kt");
        let b = root.join("B.kt");
        fs::write(&a, "class A {\n    fun one(): Int {\n        return 1\n    }\n}\n")
            .unwrap();
        fs::write(&b, "val b = 1\n").unwrap();

        let mut studio = studio_for(&root);
        studio.open_tab(&a);
        studio.open_tab(&b);
        let first = studio.save_checkpoint("base");
        let second = studio.save_checkpoint("second");
        assert_ne!(first, second);

        // Close the tabs, then change A outside the editor.
        for path in [&a, &b] {
            let index = studio
                .tabs
                .iter()
                .position(|doc| &doc.path == path)
                .unwrap();
            studio.close_tab_at(index);
        }
        fs::write(&a, "class A {\n    fun one(): Int {\n        return 99\n    }\n}\n")
            .unwrap();

        studio.preview_checkpoint(first);
        let entry = studio
            .checkpoint_preview
            .iter()
            .find(|entry| entry.path == a.display().to_string())
            .unwrap();
        assert!(entry.conflict, "{entry:?}");
        assert_eq!(entry.change, crate::checkpoint::Change::Modified);

        // A conflict is refused unless forced.
        let selected = vec![a.display().to_string()];
        let error = studio.restore_checkpoint(first, &selected, false).unwrap_err();
        assert!(error.contains("force"), "{error}");
        assert!(fs::read_to_string(&a).unwrap().contains("return 99"));

        studio.restore_checkpoint(first, &selected, true).unwrap();
        assert!(fs::read_to_string(&a).unwrap().contains("return 1"));
        // Undo returns the pre-restore text; redo the checkpoint text.
        studio.undo_checkpoint_restore().unwrap();
        assert!(fs::read_to_string(&a).unwrap().contains("return 99"));
        studio.redo_checkpoint_restore().unwrap();
        assert!(fs::read_to_string(&a).unwrap().contains("return 1"));

        // A file deleted after a checkpoint is recovered from an earlier one.
        fs::remove_file(&b).unwrap();
        studio.save_checkpoint("after delete");
        studio.preview_checkpoint(first);
        let deleted = studio
            .checkpoint_preview
            .iter()
            .find(|entry| entry.path == b.display().to_string())
            .unwrap();
        assert!(!deleted.conflict, "{deleted:?}");
        studio
            .restore_checkpoint(first, &[b.display().to_string()], false)
            .unwrap();
        assert_eq!(fs::read_to_string(&b).unwrap(), "val b = 1\n");

        // Method-level restore merges one method and keeps the rest.
        studio.open_tab(&a);
        studio.doc_mut().unwrap().text =
            "class A {\n    fun one(): Int {\n        return 99\n    }\n    fun two(): Int {\n        return 2\n    }\n}\n"
                .to_string();
        studio
            .restore_checkpoint_method(first, &a.display().to_string(), "one")
            .unwrap();
        let text = studio.doc().unwrap().text.clone();
        assert!(text.contains("return 1"), "{text}");
        assert!(text.contains("return 2"), "{text}");

        let _ = fs::remove_dir_all(&root);
    }

    #[test]
    fn performance_modes_gate_services_and_track_suspension() {
        use crate::perfmode::{Mode, Service};
        let root = scratch("performance-modes");
        let file = root.join("A.kt");
        fs::write(&file, "class A\n").unwrap();
        let mut studio = studio_for(&root);
        assert_eq!(studio.performance_mode, Mode::Balanced);
        assert_eq!(
            studio.performance_settings,
            crate::perfmode::settings(Mode::Balanced)
        );

        // Cycling updates both fields and the banner.
        studio.set_performance_mode(Mode::Lite);
        studio.cycle_performance_mode();
        assert_eq!(studio.performance_mode, Mode::Balanced);
        assert_eq!(studio.performance_settings.mode, Mode::Balanced);
        match &studio.banner {
            Some(Banner::Info(message)) => {
                assert!(message.contains("balanced mode"), "{message}")
            }
            other => panic!("expected info banner, got {other:?}"),
        }

        // Foreground services are always allowed.
        for mode in Mode::ALL {
            studio.set_performance_mode(mode);
            assert!(studio.may_start_service(Service::Build));
            assert!(studio.may_start_service(Service::Debugger));
        }

        // Lite refuses language services; Performance allows them when idle.
        studio.set_performance_mode(Mode::Lite);
        assert!(!studio.lsp_may_start());
        studio.set_performance_mode(Mode::Performance);
        assert!(studio.lsp_may_start());

        // A running build blocks background work in every mode.
        let (_tx, rx) = channel();
        studio.run = Some(Run {
            task: ":app:assembleDebug".to_string(),
            phase: RunPhase::Running,
            exit_code: None,
            log: LogBuffer::new(),
            started: None,
            child: None,
            pid: 0,
            rx,
        });
        for mode in Mode::ALL {
            studio.set_performance_mode(mode);
            assert!(!studio.lsp_may_start(), "build must block {}", mode.name());
        }
        studio.run = None;

        // A live debugger blocks it too.
        studio
            .debug
            .set_state(crate::debugger::SessionState::Paused);
        for mode in Mode::ALL {
            studio.set_performance_mode(mode);
            assert!(
                !studio.lsp_may_start(),
                "debugger must block {}",
                mode.name()
            );
        }
        studio
            .debug
            .set_state(crate::debugger::SessionState::Disconnected);

        // Unsaved work blocks it as well.
        studio.request_file(&file);
        studio.doc_mut().unwrap().text.push_str("// edit\n");
        for mode in Mode::ALL {
            studio.set_performance_mode(mode);
            assert!(
                !studio.lsp_may_start(),
                "unsaved work must block {}",
                mode.name()
            );
        }
        studio.doc_mut().unwrap().revert();
        studio.set_performance_mode(Mode::Performance);
        assert!(studio.lsp_may_start());

        // Suspension bookkeeping: foreground refused, background stays listed.
        studio.set_performance_mode(Mode::Balanced);
        assert!(studio.suspend_service(Service::Build).is_err());
        studio.suspend_service(Service::LanguageServices).unwrap();
        assert_eq!(studio.suspended_services, vec![Service::LanguageServices]);
        assert!(studio
            .suspendable_services()
            .contains(&Service::LanguageServices));
        assert!(studio.resume_service(Service::LanguageServices));
        assert!(studio.suspended_services.is_empty());
        assert!(!studio.resume_service(Service::LanguageServices));

        // Performance keeps indexing hot, so it is not suspendable there.
        studio.set_performance_mode(Mode::Performance);
        assert!(!studio.suspendable_services().contains(&Service::Indexing));

        let _ = fs::remove_dir_all(&root);
    }

    #[test]
    fn extension_host_installs_gates_and_contains_crashes() {
        let root = scratch("extension-host");
        let mut studio = studio_for(&root);

        studio
            .install_extension(
                "id = \"demo\"\nname = \"Demo\"\nversion = \"1.0.0\"\napi = \"1.0\"\npermissions = \"ProcessRun\"\nentry = \"com.example.Demo\"\n",
            )
            .unwrap();
        studio.enable_extension("demo").unwrap();
        // Refused until the permission is granted.
        let error = studio.start_extension("demo").unwrap_err();
        assert!(error.contains("Process run"), "{error}");
        studio
            .grant_extension_permission("demo", "Process run")
            .unwrap();
        studio.start_extension("demo").unwrap();

        // A second extension keeps running when the first crashes.
        studio
            .install_extension(
                "id = \"other\"\nname = \"Other\"\nversion = \"1.0.0\"\napi = \"1.0\"\nentry = \"com.example.Other\"\n",
            )
            .unwrap();
        studio.enable_extension("other").unwrap();
        studio.start_extension("other").unwrap();
        studio.extension_crashed("demo", "boom").unwrap();
        assert_eq!(studio.extension_host.crashed(), vec!["demo"]);
        assert_eq!(studio.extension_host.running(), vec!["other"]);

        // The failed extension stays listed with its permissions.
        let rows = studio.extension_rows();
        let demo = rows.iter().find(|(id, _)| id == "demo").unwrap();
        assert!(demo.1.contains("Failed"), "{demo:?}");
        assert!(demo.1.contains("Process run"), "{demo:?}");

        // An API newer than the host is rejected.
        let error = studio
            .install_extension(
                "id = \"future\"\nname = \"Future\"\nversion = \"1.0.0\"\napi = \"2.0\"\nentry = \"com.example.Future\"\n",
            )
            .unwrap_err();
        assert!(error.contains("API"), "{error}");
        assert!(!studio.extension_host.plugins.contains_key("future"));

        let _ = fs::remove_dir_all(&root);
    }

    #[test]
    fn portable_settings_round_trip_and_refuse_private_values() {
        let root = scratch("portable-settings");
        let mut source = studio_for(&root);
        source.editor_settings.font_size = 17.0;
        source.editor_settings.tab_size = 2;
        source.editor_settings.soft_wrap = true;
        source.editor_light_theme = true;
        source.preview_theme = "dark".to_string();
        source.set_performance_mode(crate::perfmode::Mode::Lite);
        source.project_width = 321.0;
        source.build_height = 222.0;
        source.structure_height = 111.0;
        source.excluded_folders = vec!["build".to_string(), "generated".to_string()];
        source
            .keymap
            .bind("save", crate::keymap::parse_chord("Ctrl+S").unwrap());

        let path = root.join("settings.json");
        source.export_portable_settings(&path).unwrap();
        let json = fs::read_to_string(&path).unwrap();
        assert!(json.contains("editor.fontSize"), "{json}");

        let mut receiver = studio_for(&root);
        let applied = receiver.import_portable_settings(&path).unwrap();
        assert!(applied.contains(&"editor.fontSize".to_string()), "{applied:?}");
        assert!(applied.contains(&"performance.mode".to_string()), "{applied:?}");
        assert_eq!(receiver.editor_settings.font_size, 17.0);
        assert_eq!(receiver.editor_settings.tab_size, 2);
        assert!(receiver.editor_settings.soft_wrap);
        assert!(receiver.editor_light_theme);
        assert_eq!(receiver.preview_theme, "dark");
        assert_eq!(receiver.performance_mode, crate::perfmode::Mode::Lite);
        assert_eq!(receiver.project_width, 321.0);
        assert_eq!(receiver.build_height, 222.0);
        assert_eq!(receiver.structure_height, 111.0);
        assert_eq!(
            receiver.excluded_folders,
            vec!["build".to_string(), "generated".to_string()]
        );
        assert!(receiver
            .keymap
            .bindings
            .iter()
            .any(|binding| binding.action == "save"));

        // A private path or token is refused with its key named.
        let private = root.join("private.json");
        fs::write(
            &private,
            "{\n  \"editor.fontSize\": \"15\",\n  \"sdk.dir\": \"C:\\\\Users\\\\real-user\\\\Android\\\\Sdk\"\n}\n",
        )
        .unwrap();
        let error = receiver.import_portable_settings(&private).unwrap_err();
        assert!(error.contains("sdk.dir"), "{error}");
        let secret = root.join("secret.json");
        fs::write(&secret, "{\"api_key\": \"abc123\"}").unwrap();
        let error = receiver.import_portable_settings(&secret).unwrap_err();
        assert!(error.contains("api_key"), "{error}");

        let _ = fs::remove_dir_all(&root);
    }

    #[test]
    fn mark_nontranslatable_inserts_once_and_validates() {
        let root = scratch("nontranslatable");
        let file = root.join("strings.xml");
        let original = "<resources>\n    <string name=\"a\">Hi</string>\n</resources>\n";
        fs::write(&file, original).unwrap();
        let mut studio = studio_for(&root);
        studio.request_file(&file);
        let offset = original.find("Hi").unwrap();
        studio.doc_mut().unwrap().set_caret(offset, offset);

        studio.mark_nontranslatable().unwrap();
        let text = studio.doc().unwrap().text.clone();
        assert!(
            text.contains("<string name=\"a\" translatable=\"false\">Hi</string>"),
            "{text}"
        );
        // One undo step back to the original.
        assert!(studio.undo());
        assert_eq!(studio.doc().unwrap().text, original);

        // A second mark on the same entry is refused.
        let offset = studio.doc().unwrap().text.find("Hi").unwrap();
        studio.doc_mut().unwrap().set_caret(offset, offset);
        studio.mark_nontranslatable().unwrap();
        let offset = studio.doc().unwrap().text.find("Hi").unwrap();
        studio.doc_mut().unwrap().set_caret(offset, offset);
        let error = studio.mark_nontranslatable().unwrap_err();
        assert!(error.contains("already"), "{error}");

        // A malformed entry is refused.
        let malformed = "<resources>\n    <string name=\"b\"\n</resources>\n";
        studio.doc_mut().unwrap().text = malformed.to_string();
        let offset = malformed.find("name").unwrap();
        studio.doc_mut().unwrap().set_caret(offset, offset);
        let error = studio.mark_nontranslatable().unwrap_err();
        assert!(error.contains("Malformed"), "{error}");

        let _ = fs::remove_dir_all(&root);
    }

    #[test]
    fn sync_cancel_and_index_readiness_are_distinct() {
        let root = scratch("sync-canceled");
        let mut studio = studio_for(&root);

        // Cancel during a running sync.
        studio.sync = SyncState::Running {
            started: std::time::Instant::now(),
        };
        let (_tx, rx) = channel();
        studio.sync_rx = Some(rx);
        studio.sync_generation = 5;
        studio.cancel_sync("user");
        assert!(matches!(studio.sync, SyncState::Canceled { .. }));
        assert!(studio.sync_rx.is_none());
        // The late answer has no receiver left.
        let (late_tx, late_rx) = channel();
        drop(late_rx);
        assert!(late_tx
            .send((5, Err::<crate::sync::SyncReport, String>("late".to_string())))
            .is_err());

        // A stale generation is ignored even if a receiver exists.
        let (tx, rx) = channel();
        studio.sync_rx = Some(rx);
        studio.sync_generation = 7;
        studio.sync = SyncState::Running {
            started: std::time::Instant::now(),
        };
        tx.send((
            6,
            Ok(crate::sync::SyncReport {
                model: crate::sync::ProjectModel {
                    gradle: "8.7".to_string(),
                    agp: None,
                    variants: Vec::new(),
                    library_modules: Vec::new(),
                },
                dependencies: Vec::new(),
            }),
        ))
        .unwrap();
        studio.poll_sync();
        assert!(
            matches!(studio.sync, SyncState::Running { .. }),
            "stale result applied: {:?}",
            studio.sync
        );

        // Index readiness distinguishes never-built from invalidated.
        fs::write(root.join("A.kt"), "class Alpha\n").unwrap();
        studio.load_project(&root);
        assert_eq!(studio.index_readiness().0, "empty");
        studio.open_class_search();
        assert_eq!(studio.index_readiness().0, "ready");
        studio.invalidate_symbol_index();
        let (label, detail) = studio.index_readiness();
        assert_eq!(label, "stale");
        assert!(detail.contains("rescan"), "{detail}");

        let _ = fs::remove_dir_all(&root);
    }

    #[test]
    fn unauthorized_device_is_explained_with_its_serial() {
        let root = scratch("unauthorized-device");
        let adb = root.join("adb.bat");
        fs::write(
            &adb,
            "@echo off\r\necho %* | findstr /C:\"devices\" >nul\r\nif not errorlevel 1 (\r\necho List of devices attached\r\necho R58M12345      unauthorized\r\n)\r\nexit /b 0\r\n",
        )
        .unwrap();

        let mut studio = studio_for(&root);
        studio.refresh_devices_from_sdk(&adb);
        assert_eq!(studio.device_infos[0].serial, "R58M12345");
        let message = studio.device_error.as_deref().unwrap_or_default();
        assert!(message.contains("R58M12345"), "{message}");
        assert!(message.contains("USB debugging"), "{message}");
        assert!(
            studio.selected_device.is_none(),
            "an unauthorized device must not be selected"
        );

        let _ = fs::remove_dir_all(&root);
    }

    #[test]
    fn refresh_devices_restarts_a_dead_server() {
        let root = scratch("refresh-devices");
        let adb = root.join("adb.bat");
        fs::write(
            &adb,
            "@echo off\r\necho %* >> \"%~dp0calls.txt\"\r\necho %* | findstr /C:\"kill-server\" >nul\r\nif not errorlevel 1 goto kill\r\necho %* | findstr /C:\"start-server\" >nul\r\nif not errorlevel 1 goto start\r\necho %* | findstr /C:\"devices\" >nul\r\nif errorlevel 1 exit /b 0\r\nif exist \"%~dp0state.flag\" goto list\r\necho cannot connect to daemon\r\nexit /b 0\r\n:list\r\necho List of devices attached\r\necho emulator-5554 device\r\nexit /b 0\r\n:start\r\nif exist \"%~dp0fail.flag\" exit /b 1\r\necho ok > \"%~dp0state.flag\"\r\nexit /b 0\r\n:kill\r\ndel \"%~dp0state.flag\" >nul 2>nul\r\nexit /b 0\r\n",
        )
        .unwrap();

        let mut studio = studio_for(&root);
        studio.refresh_devices_from_sdk(&adb);
        assert_eq!(studio.device_error, None);
        assert!(studio.devices_loaded);
        assert_eq!(studio.device_infos.len(), 1);
        assert_eq!(studio.device_infos[0].serial, "emulator-5554");

        // A restart that fails is a readable error, not an empty list.
        fs::write(root.join("fail.flag"), "").unwrap();
        fs::remove_file(root.join("state.flag")).unwrap();
        studio.device_infos.clear();
        studio.refresh_devices_from_sdk(&adb);
        assert!(studio
            .device_error
            .as_deref()
            .is_some_and(|message| message.contains("start-server")));
        assert!(!studio.devices_loaded);

        let _ = fs::remove_dir_all(&root);
    }

    #[test]
    fn boot_wait_times_out_with_a_readable_error() {
        let root = scratch("boot-wait");
        let mut studio = studio_for(&root);
        let outcome = studio.wait_for_emulator_boot_with(
            "Pixel_10a",
            "emulator-5554",
            std::time::Duration::from_millis(5),
            std::time::Duration::from_millis(1),
            |_| Ok("0".to_string()),
        );
        assert!(matches!(
            outcome,
            crate::emulator::BootOutcome::TimedOut { .. }
        ));
        match &studio.banner {
            Some(Banner::Error(message)) => {
                assert!(message.contains("did not finish booting"), "{message}");
                assert!(message.contains("emulator-5554"), "{message}");
            }
            other => panic!("expected error banner, got {other:?}"),
        }

        let booted = studio.wait_for_emulator_boot_with(
            "Pixel_10a",
            "emulator-5554",
            std::time::Duration::from_millis(5),
            std::time::Duration::from_millis(1),
            |_| Ok("sys.boot_completed=1".to_string()),
        );
        assert!(matches!(booted, crate::emulator::BootOutcome::Booted));

        let _ = fs::remove_dir_all(&root);
    }

    #[test]
    fn local_diagnostics_merge_with_server() {
        let root = scratch("local-diag");
        let file = root.join("Main.kt");
        let text = format!("// TODO: fix\n{}\n", "x".repeat(130));
        fs::write(&file, &text).unwrap();
        let mut studio = studio_for(&root);
        studio.request_file(&file);
        studio.lsp_did_change(&file);

        // No language server configured: inspections still appear.
        let local = studio.lsp_diagnostics(&file);
        let has_source = |diagnostics: &[crate::lsp::Diagnostic], source: &str| {
            diagnostics
                .iter()
                .any(|diagnostic| diagnostic.source.as_deref() == Some(source))
        };
        assert!(has_source(&local, "inspection:todo-comment"), "{local:?}");
        assert!(has_source(&local, "inspection:long-line"), "{local:?}");
        assert!(
            local
                .iter()
                .any(|diagnostic| matches!(diagnostic.severity, crate::lsp::Severity::Hint)),
            "{local:?}"
        );

        // A fake server error on line 2 is kept next to the inspection.
        let server = crate::lsp::Diagnostic {
            line: 1,
            end_line: 1,
            start_col: 0,
            end_col: 1,
            severity: crate::lsp::Severity::Error,
            message: "server error".to_string(),
            source: Some("kotlin".to_string()),
        };
        let merged = studio.merge_diagnostics(&file, &[server.clone()]);
        assert!(merged.contains(&server), "{merged:?}");
        assert!(
            merged.iter().any(|diagnostic| diagnostic
                .source
                .as_deref()
                .is_some_and(|source| source.starts_with("inspection:"))),
            "{merged:?}"
        );

        // An identical entry appears once.
        let duplicate = local[0].clone();
        let merged = studio.merge_diagnostics(&file, &[duplicate.clone()]);
        assert_eq!(
            merged
                .iter()
                .filter(|diagnostic| **diagnostic == duplicate)
                .count(),
            1,
            "{merged:?}"
        );

        let _ = fs::remove_dir_all(&root);
    }

    #[test]
    fn preview_marks_stale_on_error_and_refreshes_after_repair() {
        let root = scratch("refresh-after-error");
        let file = root.join("Home.kt");
        fs::write(&file, "@Preview\n@Composable\nfun Home() {\n}\n").unwrap();
        let mut studio = studio_for(&root);
        studio.request_file(&file);
        studio.open_compose_preview();
        let before = studio.compose_targets.len();
        assert!(before > 0);
        assert!(crate::refreshaftererror::is_clean(&studio.compile_state));

        // An error for the active file marks the preview stale, keeps targets.
        studio.note_build_output(&format!(
            "e: {}:3:1: error: unresolved reference: Foo\n",
            file.display()
        ));
        assert!(!crate::refreshaftererror::is_clean(&studio.compile_state));
        assert_eq!(studio.compile_state.errors.len(), 1);
        assert_eq!(
            studio.compose_targets.len(),
            before,
            "the last good targets must stay visible"
        );
        assert!(studio.preview_compile_summary().contains("stale"));

        // A clean rebuild clears the marker and re-expands edited targets.
        studio.doc_mut().unwrap().text =
            "@Preview\n@Preview\n@Composable\nfun Home() {\n}\n".to_string();
        studio.note_build_output("BUILD SUCCESSFUL\n");
        assert!(crate::refreshaftererror::is_clean(&studio.compile_state));
        assert!(
            studio.compose_targets.len() > before,
            "targets were not re-expanded: {:?}",
            studio.compose_targets
        );

        // An unrelated file's error does not touch the active preview.
        studio.note_build_output("e: /some/where/Other.kt:1:1: error: boom\n");
        assert!(crate::refreshaftererror::is_clean(&studio.compile_state));

        let _ = fs::remove_dir_all(&root);
    }

    #[test]
    fn project_inspections_respect_scope_and_summary() {
        let root = scratch("inspection-run");
        let a = root.join("A.kt");
        let b = root.join("B.kt");
        fs::write(&a, "// TODO: fix\n").unwrap();
        // `inspections` leaves unused imports out of scope, so the second
        // file carries a long line instead - another file-level rule.
        fs::write(&b, format!("{}\n", "x".repeat(130))).unwrap();
        let mut studio = studio_for(&root);
        studio.request_file(&a);

        // Current file: only A's finding.
        studio.run_project_inspections(InspectionScope::ActiveFile);
        assert!(
            studio
                .inspection_findings
                .iter()
                .all(|(_, path)| path == &a.display().to_string()),
            "{:?}",
            studio.inspection_findings
        );
        assert!(studio
            .inspection_findings
            .iter()
            .any(|(rule, _)| rule == "todo-comment"));
        assert!(
            studio.inspection_summary().starts_with("1 finding(s)"),
            "{}",
            studio.inspection_summary()
        );

        // Project scope reports both files.
        studio.run_project_inspections(InspectionScope::Project);
        let groups = studio.inspection_groups();
        assert!(groups.iter().any(|(rule, paths)| rule == "todo-comment"
            && paths.contains(&a.display().to_string())));
        assert!(groups.iter().any(|(rule, paths)| rule == "long-line"
            && paths.contains(&b.display().to_string())));
        assert!(studio.inspection_findings.len() >= 2);

        // Opening a finding lands on its path.
        let index = studio
            .inspection_hits
            .iter()
            .position(|hit| hit.path == b.display().to_string())
            .unwrap();
        studio.open_inspection(index).unwrap();
        assert_eq!(studio.doc().unwrap().path, b);

        // Empty project: clean empty summary.
        let empty = scratch("inspection-empty");
        let mut empty_studio = studio_for(&empty);
        empty_studio.run_project_inspections(InspectionScope::Project);
        assert!(empty_studio.inspection_hits.is_empty());
        assert_eq!(
            empty_studio.inspection_summary(),
            "0 finding(s) in 0 rule(s)"
        );

        let _ = fs::remove_dir_all(&root);
        let _ = fs::remove_dir_all(&empty);
    }

    #[test]
    fn manifest_component_jumps_to_the_declared_class() {
        let root = scratch("manifest-component");
        let package_dir = root.join("app/src/main/java/com/example");
        fs::create_dir_all(&package_dir).unwrap();
        let activity_text = "package com.example\n\nclass MainActivity\n";
        let service_text = "package com.example\n\nclass SyncService\n";
        fs::write(package_dir.join("MainActivity.kt"), activity_text).unwrap();
        fs::write(package_dir.join("SyncService.kt"), service_text).unwrap();
        let manifest = root.join("app/src/main/AndroidManifest.xml");
        fs::create_dir_all(manifest.parent().unwrap()).unwrap();
        let manifest_text = "<manifest xmlns:android=\"http://schemas.android.com/apk/res/android\" package=\"com.example\">\n    <application>\n        <activity android:name=\".MainActivity\" />\n        <service android:name=\".SyncService\" />\n        <activity android:name=\".GhostActivity\" />\n    </application>\n</manifest>\n";
        fs::write(&manifest, manifest_text).unwrap();

        let mut studio = studio_for(&root);
        studio.request_file(&manifest);

        // Activity component -> its class at the declaration line.
        let offset = manifest_text.find("MainActivity").unwrap();
        studio.goto_declaration_at(&manifest, offset).unwrap();
        assert!(studio.doc().unwrap().path.ends_with("MainActivity.kt"));
        let expected = activity_text
            .lines()
            .position(|line| line.contains("class MainActivity"))
            .unwrap()
            + 1;
        assert_eq!(studio.cursor.0, expected);

        // Service component follows the same path.
        studio.request_file(&manifest);
        let offset = manifest_text.find("SyncService").unwrap();
        studio.goto_declaration_at(&manifest, offset).unwrap();
        assert!(studio.doc().unwrap().path.ends_with("SyncService.kt"));
        let expected = service_text
            .lines()
            .position(|line| line.contains("class SyncService"))
            .unwrap()
            + 1;
        assert_eq!(studio.cursor.0, expected);

        // A component with no class file reports a banner, opens nothing.
        studio.request_file(&manifest);
        let offset = manifest_text.find("GhostActivity").unwrap();
        studio.goto_declaration_at(&manifest, offset).unwrap();
        assert_eq!(studio.doc().unwrap().path, manifest);
        assert_eq!(studio.doc().unwrap().text, manifest_text);
        match &studio.banner {
            Some(Banner::Error(message)) => {
                assert!(message.contains("GhostActivity"), "{message}");
                assert!(message.contains("not in this project"), "{message}");
            }
            other => panic!("expected error banner, got {other:?}"),
        }

        let _ = fs::remove_dir_all(&root);
    }

    #[test]
    fn run_test_file_derives_task_and_filter() {
        let root = scratch("run-test-file");
        let test_file = root.join("app/src/test/java/com/example/FooTest.kt");
        fs::create_dir_all(test_file.parent().unwrap()).unwrap();
        fs::write(&test_file, "package com.example\n\nclass FooTest\n").unwrap();
        let mut studio = studio_for(&root);
        studio.apply_sync(crate::sync::ProjectModel {
            gradle: "8.7".to_string(),
            agp: None,
            variants: vec![crate::sync::Variant {
                module_path: ":app".to_string(),
                module_name: "app".to_string(),
                module_dir: root.clone(),
                name: "debug".to_string(),
                build_type: "debug".to_string(),
                flavors: Vec::new(),
                application_id: "com.example".to_string(),
                resource_dirs: Vec::new(),
                java_dirs: Vec::new(),
                manifests: Vec::new(),
            }],
            library_modules: Vec::new(),
        });

        let (task, args) = studio
            .test_file_invocation(&test_file.display().to_string())
            .unwrap();
        assert_eq!(task, ":app:testDebugUnitTest");
        assert_eq!(
            args,
            vec!["--tests".to_string(), "com.example.FooTest".to_string()]
        );
        // The task only tests: it never installs or launches the app.
        assert!(
            !task.contains("install")
                && !task.contains("assemble")
                && !task.contains("start"),
            "{task}"
        );

        // A non-test source is refused with a readable error.
        let main = root.join("app/src/main/java/com/example/Main.kt");
        fs::create_dir_all(main.parent().unwrap()).unwrap();
        fs::write(&main, "package com.example\n\nclass Main\n").unwrap();
        let error = studio
            .test_file_invocation(&main.display().to_string())
            .unwrap_err();
        assert!(error.contains("not a test source"), "{error}");

        // The execution path hands the task to the Gradle runner; without a
        // wrapper it fails there instead of spawning anything.
        let error = studio
            .run_test_file(&test_file.display().to_string())
            .unwrap_err();
        assert!(error.contains("Gradle wrapper"), "{error}");

        let _ = fs::remove_dir_all(&root);
    }

    #[test]
    fn session_snapshot_exposes_unsaved_buffers_and_denials() {
        let root = scratch("session-bridge");
        let file = root.join("A.kt");
        fs::write(&file, "class A\n").unwrap();
        let mut studio = studio_for(&root);
        studio.request_file(&file);
        studio.doc_mut().unwrap().text = "class A { /* unsaved */ }\n".to_string();

        let dir = root.join("session");
        studio.start_session_bridge(&dir);
        let token = studio.session_token().to_string();
        assert!(!token.is_empty());
        let root_text = root.display().to_string();

        let snapshot =
            crate::sessionbridge::read_snapshot(&dir, &token, &root_text, now_ms(), 30_000)
                .unwrap();
        assert_eq!(snapshot.documents[0].1, "class A { /* unsaved */ }\n");
        // The file on disk still has the old text.
        assert_eq!(fs::read_to_string(&file).unwrap(), "class A\n");

        assert_eq!(
            crate::sessionbridge::read_snapshot(&dir, "wrong", &root_text, now_ms(), 30_000),
            Err(crate::sessionbridge::Denial::WrongToken)
        );
        assert_eq!(
            crate::sessionbridge::read_snapshot(&dir, &token, "C:\\elsewhere", now_ms(), 30_000),
            Err(crate::sessionbridge::Denial::OutsideRoot)
        );
        assert_eq!(
            crate::sessionbridge::read_snapshot(&dir, &token, &root_text, now_ms() + 1_000, 0),
            Err(crate::sessionbridge::Denial::Stale)
        );

        studio.stop_session_bridge();
        assert_eq!(
            crate::sessionbridge::read_snapshot(&dir, &token, &root_text, now_ms(), 30_000),
            Err(crate::sessionbridge::Denial::Missing)
        );

        let _ = fs::remove_dir_all(&root);
    }

    #[cfg(windows)]
    #[test]
    fn resource_usage_and_active_workers_track_the_build_child() {
        let root = scratch("resource-usage");
        let mut studio = studio_for(&root);
        let (_tx, rx) = channel();
        let child = spawn_sleeper();
        let pid = child.id();
        studio.run = Some(Run {
            task: ":app:assembleDebug".to_string(),
            phase: RunPhase::Running,
            exit_code: None,
            log: LogBuffer::new(),
            started: Some(std::time::Instant::now()),
            child: Some(child),
            pid,
            rx,
        });

        let usage = studio.resource_usage();
        assert!(usage.ide_private_bytes > 0, "{usage:?}");
        assert!(usage.ide_working_set_bytes > 0, "{usage:?}");
        assert_eq!(usage.helper_processes, 1);
        assert!(usage.helper_working_set_bytes > 0, "{usage:?}");
        assert_eq!(studio.active_workers(), 1);

        // Reaping the build child clears both counters.
        studio.cancel_run();
        assert_eq!(studio.active_workers(), 0);
        assert_eq!(studio.resource_usage().helper_processes, 0);

        let _ = fs::remove_dir_all(&root);
    }

    #[test]
    fn session_bridge_starts_with_the_project_and_stops_on_close() {
        let root = scratch("session-auto");
        let mut studio = studio_for(&root);
        let dir = root.join(".idea").join("rstudio-session");
        assert!(dir.join("session.json").is_file(), "snapshot missing");

        let command = studio.session_bridge_command().unwrap();
        assert!(command.contains("rstudio mcp --session"), "{command}");
        assert!(command.contains(&dir.display().to_string()), "{command}");
        assert!(command.contains(studio.session_token()), "{command}");

        studio.close_project();
        assert!(!dir.join("session.json").exists());
        assert!(studio.session_bridge_command().is_none());

        let _ = fs::remove_dir_all(&root);
    }

    #[test]
    fn logcat_state_tracks_ps_pause_clear_and_package() {
        let root = scratch("logcat-state");
        let adb = root.join("adb.bat");
        fs::write(
            &adb,
            "@echo off\r\necho %* >> \"%~dp0calls.txt\"\r\necho %* | findstr /C:\" shell ps\" >nul\r\nif not errorlevel 1 goto ps\r\necho %* | findstr /C:\" logcat\" >nul\r\nif not errorlevel 1 goto log\r\nexit /b 0\r\n:ps\r\necho USER PID PPID NAME\r\necho u0_a1 1234 1 com.example.app\r\nexit /b 0\r\n:log\r\necho 06-11 12:00:00.123  1234  5678 I Tag: hello\r\nexit /b 0\r\n",
        )
        .unwrap();

        let mut studio = studio_for(&root);
        studio.sdk_location = Some(crate::sdk::SdkLocation {
            root: root.clone(),
            adb: Some(adb.clone()),
            emulator: None,
            avdmanager: None,
            sdkmanager: None,
        });
        studio.selected_device = Some("emulator-5554".to_string());
        studio.start_logcat_with(&adb);
        assert!(
            studio.logcat_ps_output.contains("com.example.app"),
            "{}",
            studio.logcat_ps_output
        );
        // The stream reader is a thread; drain it with a bounded wait.
        let deadline = std::time::Instant::now() + std::time::Duration::from_secs(5);
        while studio
            .logcat_log
            .iter()
            .all(|line| !line.contains("hello"))
            && std::time::Instant::now() < deadline
        {
            studio.poll_logcat();
            std::thread::sleep(std::time::Duration::from_millis(20));
        }
        assert!(studio
            .logcat_log
            .iter()
            .any(|line| line.contains("hello")));

        // Pausing keeps incoming lines out of the view.
        studio.logcat_paused = true;
        assert!(!studio.accept_logcat_line(
            "06-11 12:00:00.123  1234  5678 I Tag: paused",
            studio.logcat_generation
        ));

        // Clear bumps the generation; stale lines are rejected.
        studio.logcat_paused = false;
        let generation = studio.logcat_generation;
        studio.clear_logcat();
        assert_eq!(studio.logcat_generation, generation + 1);
        assert!(studio.logcat_log.is_empty());
        assert!(!studio.accept_logcat_line("stale", generation));
        assert!(studio.accept_logcat_line("fresh", studio.logcat_generation));

        // Package filter keeps only the app pid's lines.
        studio.logcat_paused = false;
        studio.clear_logcat();
        studio.accept_logcat_line(
            "06-11 12:00:00.123  1234  5678 I Tag: app line",
            studio.logcat_generation,
        );
        studio.accept_logcat_line(
            "06-11 12:00:00.123  9999  5678 I Tag: other line",
            studio.logcat_generation,
        );
        studio.configs.push(RunConfig {
            label: "app".to_string(),
            task: ":app:assembleDebug".to_string(),
            module: ":app".to_string(),
            variant: "debug".to_string(),
            module_dir: root.clone(),
            application_id: "com.example.app".to_string(),
        });
        studio.selected_config = 0;
        let removed = studio.filter_logcat_to_package();
        assert_eq!(removed, 1);
        let text = studio.logcat_log.text();
        assert!(text.contains("app line"), "{text}");
        assert!(!text.contains("other line"), "{text}");

        let _ = fs::remove_dir_all(&root);
    }

    #[test]
    fn debug_client_transmits_and_detaches_cleanly() {
        let root = scratch("debug-transmit");
        let adb = root.join("adb.bat");
        fs::write(&adb, "@echo off\r\nexit /b 0\r\n").unwrap();
        let mut studio = studio_for(&root);
        studio.sdk_location = Some(crate::sdk::SdkLocation {
            root: root.clone(),
            adb: Some(adb.clone()),
            emulator: None,
            avdmanager: None,
            sdkmanager: None,
        });

        // One queued reply for the frames command, sent with request id 1.
        let reply = crate::jdwp::encode_reply(1, 0, &[]);
        studio.debug_client = Some(crate::debugger_client::DebuggerClient::new(
            SessionTransport(Box::new(FakeJdwp::new(vec![reply]))),
        ));
        studio.debug_request_id = 1;
        let command = crate::debugger::frames(102, 0, u32::MAX, 8);
        assert_eq!(studio.send_debug_command(&command).unwrap(), 1);

        // The reply payload lands in the existing frame list.
        let mut writer = crate::jdwp::Writer::new();
        writer
            .u4(1)
            .id(11, 8)
            .u1(1)
            .id(21, 8)
            .id(31, 8)
            .u8(0);
        studio
            .read_debug_reply(&command, &writer.into_bytes())
            .unwrap();
        assert_eq!(studio.debug.frames.len(), 1);
        assert_eq!(studio.debug.frames[0].id, 11);

        // A stale suspension id is rejected once the thread list is known.
        let mut threads = crate::jdwp::Writer::new();
        threads.u4(1).id(101, 8).string("main");
        studio.load_debug_threads(&threads.into_bytes());
        studio
            .debug
            .set_state(crate::debugger::SessionState::Running);
        assert!(!studio.accept_debug_suspension(999));
        assert!(matches!(studio.banner, Some(Banner::Error(_))));
        assert!(studio.accept_debug_suspension(101));

        // Detach drops the client, the forward and the process id.
        studio.debug_forward = Some((adb, "emulator-5554".to_string(), 27183));
        studio.debug_process = Some(4242);
        studio.stop_debug_session();
        assert!(studio.debug_client.is_none());
        assert!(studio.debug_forward.is_none());
        assert!(studio.debug_process.is_none());

        let _ = fs::remove_dir_all(&root);
    }
}
