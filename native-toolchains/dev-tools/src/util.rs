//! Shared reporting, filesystem walking, and text helpers for `rstudio-devtools`.

use std::fs;
use std::path::{Path, PathBuf};

use serde::{Deserialize, Serialize};

/// Severity of a diagnostic finding.
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum Severity {
    Info,
    Warning,
    Error,
}

impl Severity {
    pub fn as_str(self) -> &'static str {
        match self {
            Severity::Info => "info",
            Severity::Warning => "warning",
            Severity::Error => "error",
        }
    }
}

/// A single finding reported by any checker or linter.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct Finding {
    pub tool: String,
    pub rule: String,
    pub severity: Severity,
    pub file: String,
    pub line: usize,
    pub column: usize,
    pub message: String,
}

impl Finding {
    pub fn new(
        tool: &str,
        rule: &str,
        severity: Severity,
        file: impl Into<String>,
        line: usize,
        column: usize,
        message: impl Into<String>,
    ) -> Self {
        Self {
            tool: tool.to_string(),
            rule: rule.to_string(),
            severity,
            file: file.into(),
            line: line.max(1),
            column: column.max(1),
            message: message.into(),
        }
    }
}

/// Result of running one tool over a target path or text.
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct ToolReport {
    pub tool: String,
    pub files_scanned: usize,
    pub files_modified: usize,
    pub findings: Vec<Finding>,
    pub skipped: Vec<String>,
    pub exit_code: i32,
}

impl ToolReport {
    pub fn new(tool: &str, exit_code_on_findings: i32) -> Self {
        Self {
            tool: tool.to_string(),
            files_scanned: 0,
            files_modified: 0,
            findings: Vec::new(),
            skipped: Vec::new(),
            exit_code: exit_code_on_findings,
        }
    }

    pub fn sort_findings(&mut self) {
        self.findings.sort_by(|a, b| {
            a.file
                .cmp(&b.file)
                .then_with(|| a.line.cmp(&b.line))
                .then_with(|| a.column.cmp(&b.column))
                .then_with(|| a.rule.cmp(&b.rule))
        });
    }

    pub fn status_code(&self) -> i32 {
        if self.findings.is_empty() {
            0
        } else {
            self.exit_code
        }
    }

    pub fn format_text(&self) -> String {
        let mut out = String::new();
        for f in &self.findings {
            out.push_str(&format!(
                "{}:{}:{}: [{}] {}: {}\n",
                f.file,
                f.line,
                f.column,
                f.severity.as_str(),
                f.rule,
                f.message
            ));
        }
        if self.findings.is_empty() {
            out.push_str(&format!(
                "{}: ok ({} file(s) scanned, {} modified)\n",
                self.tool, self.files_scanned, self.files_modified
            ));
        } else {
            out.push_str(&format!(
                "{}: {} finding(s) in {} file(s) scanned ({} modified)\n",
                self.tool,
                self.findings.len(),
                self.files_scanned,
                self.files_modified
            ));
        }
        for note in &self.skipped {
            out.push_str(&format!("note: {note}\n"));
        }
        out
    }

    pub fn format_json(&self) -> String {
        serde_json::to_string_pretty(self).unwrap_or_else(|_| "{}".to_string()) + "\n"
    }
}

/// Output mode selected via CLI flags.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum OutputFormat {
    Text,
    Json,
}

/// Parsed common CLI options for tool subcommands.
#[derive(Debug, Clone)]
pub struct ToolArgs {
    pub paths: Vec<PathBuf>,
    pub check_only: bool,
    pub fix: bool,
    pub json: bool,
    pub config: Option<PathBuf>,
    pub max_line_length: Option<usize>,
    pub extra: Vec<String>,
}

impl ToolArgs {
    pub fn parse(raw: &[String]) -> Self {
        let mut paths = Vec::new();
        let mut check_only = false;
        let mut fix = false;
        let mut json = false;
        let mut config = None;
        let mut max_line_length = None;
        let mut extra = Vec::new();
        let mut i = 0;
        while i < raw.len() {
            match raw[i].as_str() {
                "--check" | "-lint" | "--dry-run" | "--noout" => check_only = true,
                "--fix" | "--write" | "--write-changes" => fix = true,
                "--json" => json = true,
                "--format" => {
                    if let Some(val) = raw.get(i + 1) {
                        if val.eq_ignore_ascii_case("json") {
                            json = true;
                        } else {
                            extra.push(raw[i].clone());
                            extra.push(val.clone());
                        }
                        i += 1;
                    }
                }
                "--config" | "-c" => {
                    if let Some(val) = raw.get(i + 1) {
                        config = Some(PathBuf::from(val));
                        i += 1;
                    }
                }
                "--max-line-length" => {
                    if let Some(val) = raw.get(i + 1) {
                        max_line_length = val.parse().ok();
                        i += 1;
                    }
                }
                arg if arg.starts_with("--max-line-length=") => {
                    max_line_length = arg["--max-line-length=".len()..].parse().ok();
                }
                arg if arg.starts_with('-') => extra.push(arg.to_string()),
                path => paths.push(PathBuf::from(path)),
            }
            i += 1;
        }
        if paths.is_empty() {
            paths.push(PathBuf::from("."));
        }
        Self {
            paths,
            check_only,
            fix,
            json,
            config,
            max_line_length,
            extra,
        }
    }

    pub fn output_format(&self) -> OutputFormat {
        if self.json {
            OutputFormat::Json
        } else {
            OutputFormat::Text
        }
    }

    pub fn root(&self) -> &Path {
        self.paths.first().map(PathBuf::as_path).unwrap_or(Path::new("."))
    }
}

/// Directories skipped by default during recursive project walks.
const SKIP_DIRS: &[&str] = &[
    ".git",
    ".hg",
    ".svn",
    "node_modules",
    "target",
    "dist",
    "build",
    "_build",
    ".venv",
    "venv",
    "__pycache__",
    ".pytest_cache",
    ".idea",
    ".vscode",
    "vendor",
];

/// Maximum file size scanned by text-based checkers (4 MiB).
pub const MAX_FILE_BYTES: u64 = 4 * 1024 * 1024;
/// Maximum number of files visited in a single walk to keep runtime bounded.
pub const MAX_FILES: usize = 5000;

/// Collect files under `roots` matching `predicate(path)`.
pub fn collect_files(roots: &[PathBuf], predicate: impl Fn(&Path) -> bool) -> Vec<PathBuf> {
    let mut out = Vec::new();
    for root in roots {
        if root.is_file() {
            if predicate(root) {
                out.push(root.clone());
            }
        } else if root.is_dir() {
            walk_dir(root, &predicate, &mut out);
        }
        if out.len() >= MAX_FILES {
            break;
        }
    }
    out.sort();
    out.dedup();
    out
}

fn walk_dir(dir: &Path, predicate: &impl Fn(&Path) -> bool, out: &mut Vec<PathBuf>) {
    if out.len() >= MAX_FILES {
        return;
    }
    let Ok(entries) = fs::read_dir(dir) else {
        return;
    };
    let mut items: Vec<PathBuf> = entries.flatten().map(|e| e.path()).collect();
    items.sort();
    for path in items {
        if out.len() >= MAX_FILES {
            break;
        }
        if path.is_dir() {
            let name = path
                .file_name()
                .and_then(|n| n.to_str())
                .unwrap_or_default();
            if SKIP_DIRS.contains(&name) {
                continue;
            }
            walk_dir(&path, predicate, out);
        } else if path.is_file() && predicate(&path) {
            out.push(path);
        }
    }
}

/// Read a UTF-8 text file safely, skipping files larger than `MAX_FILE_BYTES` or binary content.
pub fn read_text_file(path: &Path) -> Result<Option<String>, String> {
    let meta = fs::metadata(path).map_err(|e| format!("{}: {e}", path.display()))?;
    if meta.len() > MAX_FILE_BYTES {
        return Ok(None);
    }
    let bytes = fs::read(path).map_err(|e| format!("{}: {e}", path.display()))?;
    if bytes.iter().take(8192).any(|&b| b == 0) {
        return Ok(None);
    }
    match String::from_utf8(bytes) {
        Ok(text) => Ok(Some(text)),
        Err(_) => Ok(None),
    }
}

/// Normalize a path for display relative to `base`, using forward slashes.
pub fn display_rel(path: &Path, base: &Path) -> String {
    let shown = path.strip_prefix(base).unwrap_or(path);
    let text = shown.to_string_lossy().replace('\\', "/");
    if text.is_empty() {
        path.file_name()
            .and_then(|n| n.to_str())
            .unwrap_or(".")
            .to_string()
    } else {
        text
    }
}

/// Lowercase file extension without the leading dot.
pub fn ext_lower(path: &Path) -> String {
    path.extension()
        .and_then(|e| e.to_str())
        .map(|s| s.to_ascii_lowercase())
        .unwrap_or_default()
}

/// Lowercase file basename.
pub fn name_lower(path: &Path) -> String {
    path.file_name()
        .and_then(|n| n.to_str())
        .map(|s| s.to_ascii_lowercase())
        .unwrap_or_default()
}

/// Check if a line starts/ends a Markdown fenced code block.
pub fn update_fence(line: &str, active: &mut Option<(char, usize)>) -> bool {
    let trimmed = line.trim_start_matches(' ');
    let indent = line.len() - trimmed.len();
    if indent >= 4 && active.is_none() {
        return false;
    }
    if let Some((marker, count)) = *active {
        let n = trimmed.bytes().take_while(|&b| b == marker as u8).count();
        if n >= count && trimmed[n..].trim().is_empty() {
            *active = None;
        }
        return true;
    }
    if let Some(ch @ ('`' | '~')) = trimmed.chars().next() {
        let count = trimmed.bytes().take_while(|&b| b == ch as u8).count();
        if count >= 3 {
            *active = Some((ch, count));
            return true;
        }
    }
    false
}

/// Strip line endings (`\r\n` or `\n`) while preserving the content.
pub fn strip_eol(line: &str) -> &str {
    line.strip_suffix('\n')
        .unwrap_or(line)
        .strip_suffix('\r')
        .unwrap_or_else(|| line.strip_suffix('\n').unwrap_or(line))
}

/// Convert a GitHub-style Markdown heading into an anchor slug.
pub fn slugify(heading: &str) -> String {
    let mut out = String::new();
    let mut prev_dash = false;
    for ch in heading.trim().chars() {
        if ch.is_alphanumeric() {
            for low in ch.to_lowercase() {
                out.push(low);
            }
            prev_dash = false;
        } else if (ch.is_whitespace() || ch == '-' || ch == '_') && !out.is_empty() && !prev_dash {
            out.push('-');
            prev_dash = true;
        }
    }
    while out.ends_with('-') {
        out.pop();
    }
    out
}

/// Split an identifier or text token into camelCase / snake_case subwords.
pub fn split_ident_words(token: &str) -> Vec<&str> {
    let mut out = Vec::new();
    for part in token.split(|c: char| !c.is_ascii_alphabetic()) {
        if part.is_empty() {
            continue;
        }
        let bytes = part.as_bytes();
        let mut start = 0;
        for i in 1..bytes.len() {
            let prev = bytes[i - 1];
            let cur = bytes[i];
            let next = bytes.get(i + 1).copied();
            let boundary = (prev.is_ascii_lowercase() && cur.is_ascii_uppercase())
                || (prev.is_ascii_uppercase()
                    && cur.is_ascii_uppercase()
                    && next.is_some_and(|n| n.is_ascii_lowercase()));
            if boundary {
                if i > start {
                    out.push(&part[start..i]);
                }
                start = i;
            }
        }
        if start < part.len() {
            out.push(&part[start..]);
        }
    }
    out
}

/// Load the first existing config file among `candidates` under `root`.
pub fn read_config(explicit: Option<&Path>, root: &Path, candidates: &[&str]) -> Option<String> {
    if let Some(path) = explicit {
        return fs::read_to_string(path).ok();
    }
    for name in candidates {
        let p = root.join(name);
        if p.is_file() {
            if let Ok(text) = fs::read_to_string(&p) {
                return Some(text);
            }
        }
    }
    None
}
