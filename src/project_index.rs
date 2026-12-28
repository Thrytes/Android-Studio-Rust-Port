//! Indexed symbol navigation across a project.
//!
//! The editor's "Go to Symbol" popup must answer while the user types, so the
//! project is scanned once into a flat list of [`Entry`] values and each query
//! is a filter over that list instead of a rescan of every file. `update` and
//! `remove` keep the list in sync with the files that actually changed.
//!
//! The scanner is deliberately not a compiler front end: it is a line scanner
//! for the declaration shapes Kotlin, Java and Groovy developers navigate to
//! (`class`, `interface`, `enum`, `object`, `record`, `fun`, `val`, `var`).
//! Comments and string literal bodies are blanked out first, so a `class`
//! inside a comment or a `"fun fake("` string never becomes a symbol.

/// One declaration found in a project file.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Entry {
    /// Declared name, e.g. `MainActivity`.
    pub name: String,
    /// Short kind tag: `class`, `interface`, `enum`, `object`, `record`,
    /// `fun`, `val` or `var`.
    pub suffix: String,
    /// File the declaration lives in, exactly as passed to `build`/`update`.
    pub path: String,
    /// 1-based line in the file.
    pub line: usize,
}

/// All declarations of a project, queryable by name.
///
/// Entries stay sorted by `(path, line, name)` so a single-file change can be
/// applied with one splice instead of re-sorting the whole project.
#[derive(Clone)]
pub struct ProjectIndex {
    entries: Vec<Entry>,
}

impl Default for ProjectIndex {
    fn default() -> Self {
        Self {
            entries: Vec::new(),
        }
    }
}

impl ProjectIndex {
    /// Scan every `(path, text)` pair into a fresh index.
    pub fn build(files: &[(String, &str)]) -> Self {
        // Scan each file once, then sort once: sorting after every file made
        // the build cost grow with files squared (each `update` re-sorted all
        // entries collected so far).
        let mut entries: Vec<Entry> = Vec::new();
        let mut seen = std::collections::HashSet::new();
        for (path, text) in files {
            // A repeated path replaces its earlier scan, exactly like `update`.
            if !seen.insert(path.as_str()) {
                let range = path_range_in(&entries, path);
                entries.drain(range);
            }
            entries.extend(scan(path, text));
        }
        entries.sort_by(|a, b| {
            a.path
                .cmp(&b.path)
                .then_with(|| a.line.cmp(&b.line))
                .then_with(|| a.name.cmp(&b.name))
        });
        Self { entries }
    }

    /// Replace the entries of `path` with a fresh scan of `text`.
    ///
    /// Only the changed file is rescanned. Its old entries are contiguous in
    /// the sorted vector, so one splice keeps project order without touching
    /// the other files' entries or re-sorting the tree.
    pub fn update(&mut self, path: &str, text: &str) {
        let range = path_range_in(&self.entries, path);
        let mut fresh = scan(path, text);
        fresh.sort_by(|a, b| a.line.cmp(&b.line).then_with(|| a.name.cmp(&b.name)));
        self.entries.splice(range, fresh);
    }

    /// Drop every entry that belongs to `path`.
    pub fn remove(&mut self, path: &str) {
        let range = path_range_in(&self.entries, path);
        if !range.is_empty() {
            self.entries.drain(range);
        }
    }

    /// Case-insensitive substring search over names (and paths as a fallback).
    ///
    /// Results are grouped by how well the name matches: exact name, name
    /// prefix, name substring, then entries whose path matches instead. Within
    /// a group they are ordered by name, path and line so the popup does not
    /// jump around between identical queries. ASCII matching avoids per-entry
    /// lowercase allocations.
    pub fn query(&self, name: &str) -> Vec<&Entry> {
        let needle = name.to_lowercase();
        let mut hits: Vec<(u8, &Entry)> = self
            .entries
            .iter()
            .filter_map(|entry| rank(entry, &needle).map(|rank| (rank, entry)))
            .collect();
        hits.sort_by(|(rank_a, a), (rank_b, b)| {
            rank_a
                .cmp(rank_b)
                .then_with(|| cmp_lower(&a.name, &b.name))
                .then_with(|| a.name.cmp(&b.name))
                .then_with(|| a.path.cmp(&b.path))
                .then_with(|| a.line.cmp(&b.line))
        });
        hits.into_iter().map(|(_, entry)| entry).collect()
    }

    /// Number of indexed declarations.
    pub fn len(&self) -> usize {
        self.entries.len()
    }

    /// Whether the index holds no declarations.
    pub fn is_empty(&self) -> bool {
        self.entries.is_empty()
    }
}

/// Sorted range of entries whose path equals `path`.
fn path_range_in(entries: &[Entry], path: &str) -> std::ops::Range<usize> {
    let start = entries.partition_point(|entry| entry.path.as_str() < path);
    let end = start + entries[start..].partition_point(|entry| entry.path.as_str() == path);
    start..end
}

/// Case-insensitive equality against an already lowercased needle.
fn eq_folded(hay: &str, needle_lower: &str) -> bool {
    if hay.is_ascii() && needle_lower.is_ascii() {
        hay.eq_ignore_ascii_case(needle_lower)
    } else {
        hay.to_lowercase() == needle_lower
    }
}

/// Case-insensitive prefix test against an already lowercased needle.
fn starts_folded(hay: &str, needle_lower: &str) -> bool {
    if hay.is_ascii() && needle_lower.is_ascii() {
        hay.as_bytes()
            .get(..needle_lower.len())
            .is_some_and(|prefix| prefix.eq_ignore_ascii_case(needle_lower.as_bytes()))
    } else {
        hay.to_lowercase().starts_with(needle_lower)
    }
}

/// Case-insensitive substring test against an already lowercased needle.
fn contains_folded(hay: &str, needle_lower: &str) -> bool {
    if needle_lower.is_empty() {
        return true;
    }
    if hay.is_ascii() && needle_lower.is_ascii() {
        let hay = hay.as_bytes();
        let needle = needle_lower.as_bytes();
        hay.windows(needle.len())
            .any(|window| window.eq_ignore_ascii_case(needle))
    } else {
        hay.to_lowercase().contains(needle_lower)
    }
}

/// Compare two names case-insensitively, without allocation for ASCII.
fn cmp_lower(a: &str, b: &str) -> std::cmp::Ordering {
    if a.is_ascii() && b.is_ascii() {
        let mut left = a.bytes().map(|byte| byte.to_ascii_lowercase());
        let mut right = b.bytes().map(|byte| byte.to_ascii_lowercase());
        loop {
            match (left.next(), right.next()) {
                (Some(x), Some(y)) => match x.cmp(&y) {
                    std::cmp::Ordering::Equal => {}
                    other => return other,
                },
                (None, None) => return std::cmp::Ordering::Equal,
                (None, Some(_)) => return std::cmp::Ordering::Less,
                (Some(_), None) => return std::cmp::Ordering::Greater,
            }
        }
    } else {
        a.to_lowercase().cmp(&b.to_lowercase())
    }
}

/// Match tier of `entry` for an already lowercased `needle`.
///
/// Lower is better: `0` exact name, `1` name prefix, `2` name substring,
/// `3` path substring. `None` means the entry does not match at all.
fn rank(entry: &Entry, needle: &str) -> Option<u8> {
    if needle.is_empty() {
        // An empty query keeps everything; treat it as a plain name match so
        // the caller can show the whole index while the user types.
        return Some(2);
    }
    if eq_folded(&entry.name, needle) {
        Some(0)
    } else if starts_folded(&entry.name, needle) {
        Some(1)
    } else if contains_folded(&entry.name, needle) {
        Some(2)
    } else if contains_folded(&entry.path, needle) {
        Some(3)
    } else {
        None
    }
}

/// Result of one incremental sync.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct SyncReport {
    pub created: usize,
    pub updated: usize,
    pub removed: usize,
    pub unchanged: usize,
    pub unreadable: usize,
    /// True when the cancellation callback stopped the pass before it finished.
    pub cancelled: bool,
}

impl SyncReport {
    /// Files whose index entries were scanned again.
    pub fn changed(&self) -> usize {
        self.created + self.updated
    }

    /// Total changes applied to the index.
    pub fn total(&self) -> usize {
        self.created + self.updated + self.removed
    }
}

/// Cheap file identity captured from metadata (length + modification time).
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct FileFingerprint {
    pub len: u64,
    pub modified_secs: Option<u64>,
    pub modified_nanos: Option<u32>,
}

impl FileFingerprint {
    pub fn read(path: &std::path::Path) -> Option<Self> {
        let metadata = std::fs::metadata(path).ok()?;
        let (modified_secs, modified_nanos) = match metadata
            .modified()
            .ok()
            .and_then(|time| time.duration_since(std::time::UNIX_EPOCH).ok())
        {
            Some(duration) => (Some(duration.as_secs()), Some(duration.subsec_nanos())),
            None => (None, None),
        };
        Some(Self {
            len: metadata.len(),
            modified_secs,
            modified_nanos,
        })
    }
}

/// Persistent, incremental project symbol index.
///
/// It keeps one fingerprint per indexed file. A sync walks the project tree
/// for metadata only, reads and rescans only files whose fingerprint changed,
/// drops deleted files and applies renames as remove + create. The full parse
/// result can be saved to and loaded from disk between sessions, and a sync
/// accepts a cancellation callback so a stale background pass can stop early.
#[derive(Clone, Default)]
pub struct IncrementalIndex {
    index: ProjectIndex,
    stamps: std::collections::BTreeMap<String, FileFingerprint>,
}

impl IncrementalIndex {
    pub fn new() -> Self {
        Self::default()
    }

    /// Build from disk once (full scan) skipping `excluded` directory names.
    pub fn from_disk(
        root: &std::path::Path,
        excluded: &[&str],
        max_bytes: u64,
    ) -> std::io::Result<Self> {
        let mut index = Self::new();
        index.sync_from_disk(root, excluded, max_bytes, || false)?;
        Ok(index)
    }

    /// Bring the index up to date with disk using metadata fingerprints.
    ///
    /// Only created or modified files are read and rescanned. `cancelled` is
    /// checked between files; when it returns true the sync stops and keeps
    /// the work already applied (the next sync continues from there).
    pub fn sync_from_disk(
        &mut self,
        root: &std::path::Path,
        excluded: &[&str],
        max_bytes: u64,
        cancelled: impl FnMut() -> bool,
    ) -> std::io::Result<SyncReport> {
        self.sync_from_disk_with_progress(root, excluded, max_bytes, cancelled, |_, _| {})
    }

    /// Like [`Self::sync_from_disk`], also reporting `(done, total)` files as
    /// the pass applies changes. Used by background indexing progress.
    pub fn sync_from_disk_with_progress(
        &mut self,
        root: &std::path::Path,
        excluded: &[&str],
        max_bytes: u64,
        mut cancelled: impl FnMut() -> bool,
        mut progress: impl FnMut(usize, usize),
    ) -> std::io::Result<SyncReport> {
        let mut disk: std::collections::BTreeMap<String, FileFingerprint> =
            std::collections::BTreeMap::new();
        fn walk(
            dir: &std::path::Path,
            excluded: &[&str],
            out: &mut std::collections::BTreeMap<String, FileFingerprint>,
            cancelled: &mut impl FnMut() -> bool,
        ) -> bool {
            if cancelled() {
                return false;
            }
            let Ok(read) = std::fs::read_dir(dir) else {
                return true;
            };
            for entry in read.flatten() {
                if cancelled() {
                    return false;
                }
                let path = entry.path();
                let is_dir = match entry.file_type() {
                    Ok(kind) if kind.is_symlink() => path.is_dir(),
                    Ok(kind) => kind.is_dir(),
                    Err(_) => path.is_dir(),
                };
                if is_dir {
                    let name = entry.file_name().to_string_lossy().to_string();
                    if excluded.contains(&name.as_str()) {
                        continue;
                    }
                    if !walk(&path, excluded, out, cancelled) {
                        return false;
                    }
                } else if let Some(fingerprint) = FileFingerprint::read(&path) {
                    out.insert(path.to_string_lossy().into_owned(), fingerprint);
                }
            }
            true
        }
        let mut report = SyncReport::default();
        let walk_complete = walk(root, excluded, &mut disk, &mut cancelled);
        let total = disk.len();
        if !walk_complete {
            report.cancelled = true;
            return Ok(report);
        }

        let mut done = 0usize;
        let removed: Vec<String> = self
            .stamps
            .keys()
            .filter(|path| !disk.contains_key(*path))
            .cloned()
            .collect();
        let total = total + removed.len();
        for path in removed {
            if cancelled() {
                report.cancelled = true;
                return Ok(report);
            }
            self.index.remove(&path);
            self.stamps.remove(&path);
            report.removed += 1;
            done += 1;
        }

        for (path, fingerprint) in disk {
            if cancelled() {
                report.cancelled = true;
                return Ok(report);
            }
            match self.stamps.get(&path) {
                Some(existing) if *existing == fingerprint => {
                    report.unchanged += 1;
                    done += 1;
                    progress(done, total);
                    continue;
                }
                _ => {}
            }
            let existed = self.stamps.contains_key(&path);
            if fingerprint.len > max_bytes {
                if existed {
                    self.index.remove(&path);
                    self.stamps.remove(&path);
                }
                report.unreadable += 1;
                done += 1;
                progress(done, total);
                continue;
            }
            match std::fs::read_to_string(&path) {
                Ok(text) => {
                    self.index.update(&path, &text);
                    self.stamps.insert(path, fingerprint);
                    if existed {
                        report.updated += 1;
                    } else {
                        report.created += 1;
                    }
                }
                Err(_) => {
                    if existed {
                        self.index.remove(&path);
                        self.stamps.remove(&path);
                    }
                    report.unreadable += 1;
                }
            }
            done += 1;
            progress(done, total);
        }
        progress(total, total);
        Ok(report)
    }

    /// Apply one already-read file (save, external edit) without walking disk.
    pub fn update_file(&mut self, path: &std::path::Path, text: &str) {
        let key = path.to_string_lossy().into_owned();
        self.index.update(&key, text);
        if let Some(fingerprint) = FileFingerprint::read(path) {
            self.stamps.insert(key, fingerprint);
        } else {
            self.stamps.insert(
                key,
                FileFingerprint {
                    len: text.len() as u64,
                    modified_secs: None,
                    modified_nanos: None,
                },
            );
        }
    }

    /// Drop one file from the index (delete or rename source).
    pub fn remove_file(&mut self, path: &std::path::Path) {
        let key = path.to_string_lossy().into_owned();
        self.index.remove(&key);
        self.stamps.remove(&key);
    }

    pub fn index(&self) -> &ProjectIndex {
        &self.index
    }

    pub fn fingerprints(&self) -> &std::collections::BTreeMap<String, FileFingerprint> {
        &self.stamps
    }

    /// Save the parsed entries and fingerprints as compact JSON.
    pub fn save(&self, path: &std::path::Path) -> std::io::Result<()> {
        let entries: Vec<serde_json::Value> = self
            .index
            .entries
            .iter()
            .map(|entry| serde_json::json!([entry.name, entry.suffix, entry.path, entry.line]))
            .collect();
        let files: Vec<serde_json::Value> = self
            .stamps
            .iter()
            .map(|(path, fingerprint)| {
                serde_json::json!([
                    path,
                    fingerprint.len,
                    fingerprint.modified_secs,
                    fingerprint.modified_nanos
                ])
            })
            .collect();
        let document = serde_json::json!({
            "version": 1,
            "entries": entries,
            "files": files,
        });
        let bytes = serde_json::to_vec(&document)
            .map_err(|error| std::io::Error::new(std::io::ErrorKind::InvalidData, error))?;
        if let Some(parent) = path.parent() {
            std::fs::create_dir_all(parent)?;
        }
        std::fs::write(path, bytes)
    }

    /// Load a previously saved index. Malformed or wrong-version files fail.
    pub fn load(path: &std::path::Path) -> std::io::Result<Self> {
        let bytes = std::fs::read(path)?;
        let document: serde_json::Value = serde_json::from_slice(&bytes)
            .map_err(|error| std::io::Error::new(std::io::ErrorKind::InvalidData, error))?;
        if document.get("version").and_then(|value| value.as_u64()) != Some(1) {
            return Err(std::io::Error::new(
                std::io::ErrorKind::InvalidData,
                "unsupported project index version",
            ));
        }
        let mut entries = Vec::new();
        if let Some(list) = document.get("entries").and_then(|value| value.as_array()) {
            for item in list {
                let fields = item.as_array();
                let Some(fields) = fields.filter(|fields| fields.len() == 4) else {
                    continue;
                };
                let (Some(name), Some(suffix), Some(path), Some(line)) = (
                    fields[0].as_str(),
                    fields[1].as_str(),
                    fields[2].as_str(),
                    fields[3].as_u64(),
                ) else {
                    continue;
                };
                entries.push(Entry {
                    name: name.to_string(),
                    suffix: suffix.to_string(),
                    path: path.to_string(),
                    line: line as usize,
                });
            }
        }
        entries.sort_by(|a, b| {
            a.path
                .cmp(&b.path)
                .then_with(|| a.line.cmp(&b.line))
                .then_with(|| a.name.cmp(&b.name))
        });
        let mut stamps = std::collections::BTreeMap::new();
        if let Some(list) = document.get("files").and_then(|value| value.as_array()) {
            for item in list {
                let fields = item.as_array();
                let Some(fields) = fields.filter(|fields| fields.len() == 4) else {
                    continue;
                };
                let Some(path) = fields[0].as_str() else {
                    continue;
                };
                stamps.insert(
                    path.to_string(),
                    FileFingerprint {
                        len: fields[1].as_u64().unwrap_or(0),
                        modified_secs: fields[2].as_u64(),
                        modified_nanos: fields[3].as_u64().map(|value| value as u32),
                    },
                );
            }
        }
        Ok(Self {
            index: ProjectIndex { entries },
            stamps,
        })
    }
}

/// What survives across lines while blanking comments and strings.
#[derive(Default)]
struct ScanState {
    block_comment: bool,
    triple_string: bool,
}

/// Scan `text` for declarations, tagging them with `path`.
fn scan(path: &str, text: &str) -> Vec<Entry> {
    let mut out = Vec::new();
    let mut state = ScanState::default();
    for (index, raw) in text.lines().enumerate() {
        let code = code_only(raw, &mut state);
        out.extend(declarations_on(path, &code, index + 1));
    }
    out
}

/// Blank out comments and string/char literal bodies, keeping code intact.
///
/// Block comments and Kotlin triple-quoted strings continue across lines, so
/// the caller carries the state from one line to the next. Blanked characters
/// become spaces, which keeps word boundaries where they were.
fn code_only(line: &str, state: &mut ScanState) -> String {
    let chars: Vec<char> = line.chars().collect();
    let mut out = String::with_capacity(line.len());
    let mut i = 0;
    while i < chars.len() {
        if state.block_comment {
            if chars[i] == '*' && chars.get(i + 1) == Some(&'/') {
                state.block_comment = false;
                out.push_str("  ");
                i += 2;
            } else {
                out.push(' ');
                i += 1;
            }
            continue;
        }
        if state.triple_string {
            if chars[i] == '"' && chars.get(i + 1) == Some(&'"') && chars.get(i + 2) == Some(&'"') {
                state.triple_string = false;
                out.push_str("   ");
                i += 3;
            } else {
                out.push(' ');
                i += 1;
            }
            continue;
        }
        match chars[i] {
            '/' if chars.get(i + 1) == Some(&'/') => {
                // Line comment: the rest of the line is not code.
                out.extend(std::iter::repeat_n(' ', chars.len() - i));
                i = chars.len();
            }
            '/' if chars.get(i + 1) == Some(&'*') => {
                state.block_comment = true;
                out.push_str("  ");
                i += 2;
            }
            '"' if chars.get(i + 1) == Some(&'"') && chars.get(i + 2) == Some(&'"') => {
                state.triple_string = true;
                out.push_str("   ");
                i += 3;
            }
            '"' => {
                // Regular string literal: skip to the closing quote, honoring
                // backslash escapes so `"a\"b"` ends where it should.
                out.push(' ');
                i += 1;
                while i < chars.len() {
                    if chars[i] == '\\' && i + 1 < chars.len() {
                        out.push_str("  ");
                        i += 2;
                    } else if chars[i] == '"' {
                        out.push(' ');
                        i += 1;
                        break;
                    } else {
                        out.push(' ');
                        i += 1;
                    }
                }
            }
            '\'' => {
                // Char literal, same escape rules as strings.
                out.push(' ');
                i += 1;
                while i < chars.len() {
                    if chars[i] == '\\' && i + 1 < chars.len() {
                        out.push_str("  ");
                        i += 2;
                    } else if chars[i] == '\'' {
                        out.push(' ');
                        i += 1;
                        break;
                    } else {
                        out.push(' ');
                        i += 1;
                    }
                }
            }
            c => {
                out.push(c);
                i += 1;
            }
        }
    }
    out
}

/// Words that can introduce a named type declaration.
const TYPE_KEYWORDS: &[&str] = &["class", "interface", "enum", "object", "record"];

fn is_type_keyword(word: &str) -> bool {
    TYPE_KEYWORDS.contains(&word)
}

/// Identifier-like words of `code` with their byte ranges.
fn words(code: &str) -> Vec<(&str, usize, usize)> {
    let bytes = code.as_bytes();
    let mut out = Vec::new();
    let mut i = 0;
    while i < bytes.len() {
        if bytes[i].is_ascii_alphanumeric() || bytes[i] == b'_' {
            let start = i;
            while i < bytes.len() && (bytes[i].is_ascii_alphanumeric() || bytes[i] == b'_') {
                i += 1;
            }
            out.push((&code[start..i], start, i));
        } else {
            i += 1;
        }
    }
    out
}

/// Declarations on one already comment/string-blanked line.
fn declarations_on(path: &str, code: &str, line: usize) -> Vec<Entry> {
    let words = words(code);
    let mut out = Vec::new();
    let mut i = 0;
    while i < words.len() {
        let (word, _, end) = words[i];
        if is_type_keyword(word) {
            // `enum class Foo`, `annotation class Foo`: the name follows the
            // last type keyword, so skip the run before reading it.
            let mut j = i + 1;
            while j < words.len() && is_type_keyword(words[j].0) {
                j += 1;
            }
            if let Some(&(name, start, _)) = words.get(j) {
                // `object : Foo`, `Foo::class.java`: the keyword is followed by
                // punctuation, so there is no declared name here.
                let gap = code[words[j - 1].2..start].trim_start();
                let anonymous = matches!(
                    gap.chars().next(),
                    Some(':') | Some('{') | Some('(') | Some('=') | Some('.')
                );
                if !anonymous {
                    if let Some(name) = clean_name(name) {
                        out.push(Entry {
                            name,
                            suffix: word.to_string(),
                            path: path.to_string(),
                            line,
                        });
                    }
                }
            }
            i = j;
            continue;
        }
        match word {
            "fun" => {
                if let Some(name) = name_after_fun(&code[end..]) {
                    out.push(Entry {
                        name,
                        suffix: "fun".to_string(),
                        path: path.to_string(),
                        line,
                    });
                }
            }
            "val" | "var" => {
                if let Some(name) = name_after_val(&code[end..]) {
                    out.push(Entry {
                        name,
                        suffix: word.to_string(),
                        path: path.to_string(),
                        line,
                    });
                }
            }
            _ => {}
        }
        i += 1;
    }
    out
}

/// Name declared by a `fun` whose keyword ends at the start of `rest`.
fn name_after_fun(rest: &str) -> Option<String> {
    let mut text = rest.trim_start();
    if let Some(generics) = text.strip_prefix('<') {
        // Skip `fun <T> ...`: generic parameters may nest (`List<Map<K, V>>`).
        let mut depth = 1usize;
        let mut end = None;
        for (index, ch) in generics.char_indices() {
            match ch {
                '<' => depth += 1,
                '>' => {
                    depth -= 1;
                    if depth == 0 {
                        end = Some(index + 1);
                        break;
                    }
                }
                _ => {}
            }
        }
        text = generics.get(end?..)?.trim_start();
    }
    // Stop at the parameter list, a return type or a type parameter list.
    let head = text
        .split(|c: char| c == '(' || c == ':' || c == '<' || c == '=' || c.is_whitespace())
        .next()?;
    // Extension functions declare the last segment: `fun String.foo()` -> foo.
    let last = head.rsplit('.').next()?;
    let name = clean_name(last)?;
    // `fun interface Foo` is an interface declaration, not a function.
    if is_type_keyword(&name) {
        return None;
    }
    Some(name)
}

/// Name declared by a `val`/`var` whose keyword ends at the start of `rest`.
fn name_after_val(rest: &str) -> Option<String> {
    let text = rest.trim_start();
    // `val (a, b) = pair` destructures into several names; there is no single
    // symbol to navigate to.
    if text.starts_with('(') {
        return None;
    }
    // Backtick names may contain spaces: ``val `my name` = 1``.
    if let Some(after) = text.strip_prefix('`') {
        let end = after.find('`')?;
        return Some(after[..end].to_string());
    }
    let head = text
        .split(|c: char| c.is_whitespace() || matches!(c, ':' | '=' | '(' | ')' | ',' | ';' | '{'))
        .next()?;
    // Extension property: `val String.size` -> size.
    let last = head.rsplit('.').next()?;
    clean_name(last)
}

/// Validate a candidate identifier, stripping Kotlin backticks.
fn clean_name(raw: &str) -> Option<String> {
    let name = raw.trim().trim_matches('`').trim();
    let first = name.chars().next()?;
    if !(first.is_alphabetic() || first == '_') {
        return None;
    }
    Some(name.to_string())
}

#[cfg(test)]
mod tests {
    use super::*;

    fn project() -> Vec<(String, &'static str)> {
        vec![
            (
                "src/Main.kt".to_string(),
                "package app\n\nclass MainActivity {\n    fun onCreate() {}\n}\n\nval count = 1\n",
            ),
            (
                "src/Util.kt".to_string(),
                "object Util {\n    fun helper(): Int = 1\n}\n",
            ),
        ]
    }

    #[test]
    fn builds_from_two_files() {
        let index = ProjectIndex::build(&project());
        // MainActivity, onCreate, count, Util, helper.
        assert_eq!(index.len(), 5);
        assert_eq!(index.query("MainActivity").len(), 1);
        assert_eq!(index.query("helper").len(), 1);
    }

    #[test]
    fn query_ranks_exact_then_prefix_then_substring_then_path() {
        let files = vec![
            (
                "src/Widget.kt".to_string(),
                "class Main\nclass MainActivity\nclass OtherMain\n",
            ),
            ("src/main/Widget.kt".to_string(), "class Widget\n"),
        ];
        let index = ProjectIndex::build(&files);
        let names: Vec<&str> = index
            .query("main")
            .iter()
            .map(|entry| entry.name.as_str())
            .collect();
        assert_eq!(names, vec!["Main", "MainActivity", "OtherMain", "Widget"]);
    }

    #[test]
    fn update_replaces_entries_for_a_path() {
        let mut index = ProjectIndex::build(&[("A.kt".to_string(), "class Alpha\n")]);
        assert_eq!(index.query("Alpha").len(), 1);

        index.update("A.kt", "class Beta\nfun gamma() {}\n");
        assert!(index.query("Alpha").is_empty());
        assert_eq!(index.query("Beta").len(), 1);
        assert_eq!(index.query("gamma").len(), 1);
        assert_eq!(index.len(), 2);
    }

    #[test]
    fn remove_drops_a_file() {
        let mut index = ProjectIndex::build(&project());
        index.remove("src/Util.kt");
        assert!(index.query("helper").is_empty());
        assert!(index.query("Util").is_empty());
        assert_eq!(index.len(), 3);
    }

    #[test]
    fn query_is_case_insensitive() {
        let index = ProjectIndex::build(&project());
        assert_eq!(index.query("MAINACT").len(), 1);
        assert_eq!(index.query("mainact").len(), 1);
        assert_eq!(index.query("MainAct").len(), 1);
    }

    #[test]
    fn no_match_returns_empty() {
        let index = ProjectIndex::build(&project());
        assert!(index.query("doesNotExist").is_empty());
    }

    #[test]
    fn comments_and_strings_are_not_symbols() {
        let files = vec![(
            "X.kt".to_string(),
            "// class Fake\n/* fun alsoFake() */\nval text = \"class FromString\"\nclass Real\n",
        )];
        let index = ProjectIndex::build(&files);
        assert!(index.query("Fake").is_empty());
        assert!(index.query("FromString").is_empty());
        let real = index.query("Real");
        assert_eq!(real.len(), 1);
        assert_eq!(real[0].line, 4);
        assert_eq!(real[0].suffix, "class");
        assert_eq!(real[0].path, "X.kt");
    }

    #[test]
    fn resolves_the_last_of_two_thousand_five_classes() {
        let files: Vec<(String, String)> = (0..2005)
            .map(|number| {
                (
                    format!("module{}/src/Item{number}.kt", number % 7),
                    format!("package p\n\nclass Item{number}\n"),
                )
            })
            .collect();
        let borrowed: Vec<(String, &str)> = files
            .iter()
            .map(|(path, text)| (path.clone(), text.as_str()))
            .collect();
        let index = ProjectIndex::build(&borrowed);
        assert_eq!(index.len(), 2005, "no class may be dropped");
        let hits = index.query("Item2004");
        assert_eq!(hits.len(), 1, "the last class must be findable");
        assert_eq!(hits[0].name, "Item2004");
        assert!(hits[0].path.ends_with("Item2004.kt"));
    }

    #[test]
    fn a_large_file_is_scanned_to_its_end() {
        // Well past half a megabyte of comments, then the only declaration.
        let mut text = String::from("package big\n\n");
        while text.len() < 1024 * 1024 {
            text.push_str("// padding padding padding padding padding\n");
        }
        text.push_str("class LateInLargeFile\n");
        let files = vec![("Big.kt".to_string(), text.as_str())];
        let index = ProjectIndex::build(&files);
        assert_eq!(index.query("LateInLargeFile").len(), 1);
    }

    #[test]
    fn incremental_operations_match_a_fresh_full_build() {
        let mut files = vec![
            (
                "a/One.kt".to_string(),
                "class One { fun first() {} }\n".to_string(),
            ),
            (
                "b/Two.kt".to_string(),
                "class Two { val value = 2 }\n".to_string(),
            ),
            (
                "c/Three.kt".to_string(),
                "class Three { fun third() {} }\n".to_string(),
            ),
        ];
        fn borrowed(files: &[(String, String)]) -> Vec<(String, &str)> {
            files
                .iter()
                .map(|(path, text)| (path.clone(), text.as_str()))
                .collect()
        }
        let mut index = ProjectIndex::build(&borrowed(&files));

        // Update in place (same path, more declarations).
        files[0].1 = "class One { fun first() {} fun second() {} val extra = 1 }\n".to_string();
        index.update(&files[0].0, &files[0].1);
        // Create a new file in the middle of sort order.
        files.insert(
            1,
            ("a/One.kt.new".to_string(), "class OneNew {}\n".to_string()),
        );
        index.update(&files[1].0, &files[1].1);
        // Rename: remove old path, add new path.
        let old = files.remove(2);
        let renamed = ("b/Renamed.kt".to_string(), old.1.replace("Two", "Renamed"));
        index.remove(&old.0);
        files.push(renamed.clone());
        index.update(&renamed.0, &renamed.1);
        // Delete a file that had entries and one that had none.
        let deleted = files.remove(0);
        index.remove(&deleted.0);
        index.remove("missing/None.kt");

        let fresh = ProjectIndex::build(&borrowed(&files));
        assert_eq!(index.len(), fresh.len());
        for query in ["One", "second", "Renamed", "third", "Three", "OneNew", ""] {
            let incremental: Vec<(&str, &str, usize)> = index
                .query(query)
                .into_iter()
                .map(|entry| (entry.name.as_str(), entry.path.as_str(), entry.line))
                .collect();
            let rebuilt: Vec<(&str, &str, usize)> = fresh
                .query(query)
                .into_iter()
                .map(|entry| (entry.name.as_str(), entry.path.as_str(), entry.line))
                .collect();
            assert_eq!(incremental, rebuilt, "query {query:?} differs");
        }
    }

    #[test]
    fn incremental_sync_handles_create_modify_delete_rename_and_reload() {
        let dir = std::env::temp_dir().join(format!(
            "rstudio-index-sync-{}-{}",
            std::process::id(),
            std::time::SystemTime::now()
                .duration_since(std::time::UNIX_EPOCH)
                .map(|d| d.as_nanos())
                .unwrap_or(0)
        ));
        let src = dir.join("src");
        std::fs::create_dir_all(&src).unwrap();
        std::fs::write(src.join("Alpha.kt"), "class Alpha { fun one() {} }\n").unwrap();
        std::fs::write(src.join("Beta.kt"), "class Beta { val two = 2 }\n").unwrap();
        std::fs::write(dir.join("Generated.kt"), "class Generated {}\n").unwrap();
        std::fs::create_dir_all(dir.join("build")).unwrap();
        std::fs::write(dir.join("build/Ignored.kt"), "class Ignored {}\n").unwrap();

        let excluded = ["build"];
        let max = 4 * 1024 * 1024;
        let mut index = IncrementalIndex::new();
        let first = index
            .sync_from_disk(&dir, &excluded, max, || false)
            .unwrap();
        assert_eq!((first.created, first.updated, first.removed), (3, 0, 0));
        assert!(index.index().query("Ignored").is_empty());
        assert_eq!(index.index().query("Alpha").len(), 2);

        // Second pass with no changes reads nothing.
        let noop = index
            .sync_from_disk(&dir, &excluded, max, || false)
            .unwrap();
        assert_eq!(noop.changed(), 0);
        assert_eq!(noop.unchanged, 3);

        // External modify (different length), create, delete and rename.
        std::fs::write(
            src.join("Alpha.kt"),
            "class Alpha { fun one() {} fun modified() {} }\n",
        )
        .unwrap();
        std::fs::write(src.join("Gamma.kt"), "class Gamma { fun three() {} }\n").unwrap();
        std::fs::remove_file(src.join("Beta.kt")).unwrap();
        let after_edit = index
            .sync_from_disk(&dir, &excluded, max, || false)
            .unwrap();
        assert_eq!(
            (after_edit.created, after_edit.updated, after_edit.removed),
            (1, 1, 1)
        );
        assert_eq!(index.index().query("modified").len(), 1);
        assert_eq!(index.index().query("three").len(), 1);
        assert_eq!(index.index().query("Gamma").len(), 2);
        assert!(index.index().query("Beta").is_empty());

        // Save, reload, and sync against a fresh full build. The saved index
        // sits outside the watched project tree so the sync does not see it as
        // a newly created source file.
        let saved = dir.with_file_name(format!(
            "{}-index.json",
            dir.file_name().unwrap_or_default().to_string_lossy()
        ));
        index.save(&saved).unwrap();
        let mut loaded = IncrementalIndex::load(&saved).unwrap();
        assert_eq!(loaded.index().len(), index.index().len());
        let after_load = loaded
            .sync_from_disk(&dir, &excluded, max, || false)
            .unwrap();
        assert_eq!(after_load.changed(), 0);
        let fresh = IncrementalIndex::from_disk(&dir, &excluded, max).unwrap();
        for query in ["Alpha", "modified", "Gamma", "three", "Generated", ""] {
            let left: Vec<String> = loaded
                .index()
                .query(query)
                .into_iter()
                .map(|e| format!("{}:{}:{}", e.name, e.path, e.line))
                .collect();
            let right: Vec<String> = fresh
                .index()
                .query(query)
                .into_iter()
                .map(|e| format!("{}:{}:{}", e.name, e.path, e.line))
                .collect();
            assert_eq!(left, right, "query {query:?} differs after reload");
        }

        // Cancellation stops early without corrupting the index.
        std::fs::write(src.join("Delta.kt"), "class Delta {}\n").unwrap();
        let cancelled = index.sync_from_disk(&dir, &excluded, max, || true).unwrap();
        assert_eq!(cancelled.created, 0);
        let finished = index
            .sync_from_disk(&dir, &excluded, max, || false)
            .unwrap();
        assert_eq!(finished.created, 1);
        assert_eq!(index.index().query("Delta").len(), 1);

        let _ = std::fs::remove_file(&saved);
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn ascii_fast_path_keeps_unicode_behavior() {
        let files = vec![
            ("src/Écran/Feature.kt".to_string(), "class Feature\n"),
            (
                "src/B.kt".to_string(),
                "class screenMain\nclass MainActivity\n",
            ),
        ];
        let index = ProjectIndex::build(&files);
        // Non-ASCII needle and path use the Unicode fallback.
        assert_eq!(index.query("écran").len(), 1);
        assert_eq!(index.query("ÉCRAN").len(), 1);
        assert_eq!(index.query("feature").len(), 1);
        // ASCII fast path stays case-insensitive and ranked.
        assert_eq!(index.query("screenmain").len(), 1);
        let names: Vec<&str> = index
            .query("main")
            .iter()
            .map(|e| e.name.as_str())
            .collect();
        assert_eq!(names, vec!["MainActivity", "screenMain"]);
    }
}
