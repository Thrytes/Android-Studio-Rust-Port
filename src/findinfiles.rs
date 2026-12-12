//! Project-wide text search for the Find in Files dialog.
//!
//! The scan runs on a worker thread. Open editor buffers are used instead of
//! the bytes on disk, so an unsaved change is searched exactly once, and files
//! under generated directories are never read. Binary files (NUL bytes or
//! invalid UTF-8) are skipped.

use std::fs;
use std::path::{Path, PathBuf};

use crate::studio::{find_all, SKIP_DIRS};

/// How much of a very long line is shown around a hit.
const PREVIEW_CHARS: usize = 260;
/// Upper bound so a broad query cannot freeze the dialog.
pub const MAX_MATCHES: usize = 1_000;
const MAX_PER_FILE: usize = 80;

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Match {
    /// 1-based line.
    pub line: usize,
    /// 1-based character column (not bytes).
    pub column: usize,
    /// Match length in characters.
    pub length: usize,
    /// The line around the hit, possibly shortened with a leading ellipsis.
    pub preview: String,
    /// Character index of the hit inside `preview`.
    pub highlight: usize,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct FileMatches {
    pub path: PathBuf,
    /// Project-relative path with forward slashes.
    pub relative: String,
    pub matches: Vec<Match>,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct SearchOutcome {
    pub generation: u64,
    pub query: String,
    pub case_sensitive: bool,
    pub files: Vec<FileMatches>,
    pub truncated: bool,
}

#[derive(Clone, Debug)]
pub struct FindInFilesState {
    pub open: bool,
    pub query: String,
    pub case_sensitive: bool,
    /// Include/exclude masks, e.g. `*.kt,*.java !build/**`.
    pub masks: String,
    /// Replacement text used by Replace All in Files.
    pub replace_with: String,
    /// Per-file preview built before a project-wide replace is applied.
    pub replace_preview: Vec<ReplacePreview>,
    pub results: Vec<FileMatches>,
    /// Flat index across all files, in display order.
    pub selected: usize,
    pub focus: bool,
    pub searching: bool,
    pub truncated: bool,
    pub error: Option<String>,
}

impl Default for FindInFilesState {
    fn default() -> Self {
        Self {
            open: false,
            query: String::new(),
            case_sensitive: false,
            masks: String::new(),
            replace_with: String::new(),
            replace_preview: Vec::new(),
            results: Vec::new(),
            selected: 0,
            focus: false,
            searching: false,
            truncated: false,
            error: None,
        }
    }
}

impl FindInFilesState {
    pub fn total_matches(&self) -> usize {
        self.results.iter().map(|f| f.matches.len()).sum()
    }

    /// The hit at a flat index as `(path, line, column, length)`.
    pub fn hit_at(&self, index: usize) -> Option<(PathBuf, usize, usize, usize)> {
        let mut current = 0;
        for file in &self.results {
            for hit in &file.matches {
                if current == index {
                    return Some((
                        file.path.clone(),
                        hit.line,
                        hit.column,
                        hit.length,
                    ));
                }
                current += 1;
            }
        }
        None
    }

    /// The selected hit as `(path, line, column, length)`.
    pub fn selected_hit(&self) -> Option<(PathBuf, usize, usize, usize)> {
        self.hit_at(self.selected)
    }

    /// Move the selection, wrapping at both ends.
    pub fn step(&mut self, delta: isize) {
        let total = self.total_matches();
        if total == 0 {
            self.selected = 0;
            return;
        }
        let next = self.selected as isize + delta;
        self.selected = next.rem_euclid(total as isize) as usize;
    }
}

fn path_key(path: &Path) -> String {
    path.to_string_lossy().replace('\\', "/").to_lowercase()
}

/// One changed line in a replace preview.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct ReplaceLine {
    /// 1-based line number.
    pub line: usize,
    pub old: String,
    pub new: String,
}

/// What a project-wide replace would do to one file.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct ReplacePreview {
    pub path: PathBuf,
    pub relative: String,
    pub occurrences: usize,
    /// Paired changed lines. Empty when the replacement inserts newlines and
    /// lines no longer correspond one to one.
    pub lines: Vec<ReplaceLine>,
}

/// Replace every occurrence of `query` in `text`, in character space.
///
/// Returns the new text and how many occurrences were replaced. Case
/// sensitivity matches the search that produced the hits.
pub fn replace_all(
    text: &str,
    query: &str,
    replacement: &str,
    case_sensitive: bool,
) -> (String, usize) {
    if query.is_empty() {
        return (text.to_string(), 0);
    }
    let hits = find_all(text, query, case_sensitive);
    if hits.is_empty() {
        return (text.to_string(), 0);
    }
    let chars: Vec<char> = text.chars().collect();
    let query_len = query.chars().count();
    let mut out = String::with_capacity(text.len());
    let mut last = 0;
    for hit in &hits {
        out.extend(chars[last..*hit].iter());
        out.push_str(replacement);
        last = hit + query_len;
    }
    out.extend(chars[last..].iter());
    (out, hits.len())
}

/// Build the preview for one file, or `None` when nothing would change.
pub fn preview_replace(
    path: &Path,
    relative: String,
    text: &str,
    query: &str,
    replacement: &str,
    case_sensitive: bool,
) -> Option<ReplacePreview> {
    let (new_text, occurrences) = replace_all(text, query, replacement, case_sensitive);
    if occurrences == 0 {
        return None;
    }
    let mut lines = Vec::new();
    if !replacement.contains('\n') {
        for (index, (old, new)) in text.lines().zip(new_text.lines()).enumerate() {
            if old != new {
                lines.push(ReplaceLine {
                    line: index + 1,
                    old: old.to_string(),
                    new: new.to_string(),
                });
            }
        }
    }
    Some(ReplacePreview {
        path: path.to_path_buf(),
        relative,
        occurrences,
        lines,
    })
}

fn is_generated_path(path: &Path, root: &Path) -> bool {
    path.strip_prefix(root)
        .unwrap_or(path)
        .components()
        .any(|part| {
            part.as_os_str()
                .to_str()
                .map(|name| SKIP_DIRS.contains(&name))
                .unwrap_or(false)
        })
}

fn decode(bytes: &[u8]) -> Option<String> {
    if bytes.iter().take(8192).any(|b| *b == 0) {
        return None;
    }
    String::from_utf8(bytes.to_vec()).ok()
}

fn preview_for(line: &str, hit: usize, query_len: usize) -> (String, usize) {
    let chars: Vec<char> = line.chars().collect();
    if chars.len() <= PREVIEW_CHARS {
        return (line.to_string(), hit);
    }
    let mut start = hit.saturating_sub(70);
    let mut end = (hit + query_len + 120).min(chars.len());
    if end - start > PREVIEW_CHARS {
        end = start + PREVIEW_CHARS;
    }
    start = start.min(end);
    let mut preview = String::new();
    if start > 0 {
        preview.push('…');
    }
    preview.extend(chars[start..end].iter());
    if end < chars.len() {
        preview.push('…');
    }
    let highlight = hit - start + usize::from(start > 0);
    (preview, highlight)
}

fn scan_text(
    path: &Path,
    relative: String,
    text: &str,
    query: &str,
    case_sensitive: bool,
    budget: &mut usize,
    truncated: &mut bool,
) -> Option<FileMatches> {
    let query_len = query.chars().count();
    if query.is_empty() || query_len == 0 {
        return None;
    }
    let mut matches = Vec::new();
    for (index, line) in text.lines().enumerate() {
        if matches.len() >= MAX_PER_FILE || *budget == 0 {
            *truncated = true;
            break;
        }
        for hit in find_all(line, query, case_sensitive) {
            if *budget == 0 {
                *truncated = true;
                break;
            }
            let (preview, highlight) = preview_for(line, hit, query_len);
            matches.push(Match {
                line: index + 1,
                column: hit + 1,
                length: query_len,
                preview,
                highlight,
            });
            *budget -= 1;
        }
    }
    (!matches.is_empty()).then_some(FileMatches {
        path: path.to_path_buf(),
        relative,
        matches,
    })
}

fn walk(
    root: &Path,
    dir: &Path,
    buffers: &mut Vec<(String, PathBuf, String)>,
    query: &str,
    case_sensitive: bool,
    budget: &mut usize,
    truncated: &mut bool,
    out: &mut Vec<FileMatches>,
) {
    if *budget == 0 {
        *truncated = true;
        return;
    }
    let Ok(entries) = fs::read_dir(dir) else {
        return;
    };
    let mut entries: Vec<_> = entries.flatten().map(|entry| entry.path()).collect();
    entries.sort();
    for path in entries {
        if *budget == 0 {
            *truncated = true;
            return;
        }
        let name = path
            .file_name()
            .map(|n| n.to_string_lossy().to_string())
            .unwrap_or_default();
        if path.is_dir() {
            if SKIP_DIRS.contains(&name.as_str()) {
                continue;
            }
            walk(
                root,
                &path,
                buffers,
                query,
                case_sensitive,
                budget,
                truncated,
                out,
            );
            continue;
        }
        if !path.is_file() {
            continue;
        }
        let key = path_key(&path);
        let text = if let Some(position) = buffers.iter().position(|(k, _, _)| *k == key) {
            let (_, _, text) = buffers.remove(position);
            Some(text)
        } else {
            fs::read(&path).ok().and_then(|bytes| decode(&bytes))
        };
        let Some(text) = text else {
            // Still consume an open buffer for a binary file so it cannot be
            // reported from the disk copy later.
            buffers.retain(|(k, _, _)| *k != key);
            continue;
        };
        let relative = path
            .strip_prefix(root)
            .unwrap_or(&path)
            .to_string_lossy()
            .replace('\\', "/");
        if let Some(file) = scan_text(
            &path,
            relative,
            &text,
            query,
            case_sensitive,
            budget,
            truncated,
        ) {
            out.push(file);
        }
    }
}

/// Search `root` for `query`, preferring the supplied open buffers.
pub fn search_project(
    root: &Path,
    buffers: &[(PathBuf, String)],
    query: &str,
    case_sensitive: bool,
) -> (Vec<FileMatches>, bool) {
    let mut pending: Vec<(String, PathBuf, String)> = buffers
        .iter()
        .map(|(path, text)| (path_key(path), path.clone(), text.clone()))
        .collect();
    let mut out = Vec::new();
    let mut budget = MAX_MATCHES;
    let mut truncated = false;
    walk(
        root,
        root,
        &mut pending,
        query,
        case_sensitive,
        &mut budget,
        &mut truncated,
        &mut out,
    );

    // Open files that are not on disk yet (or were skipped above) still belong
    // to the project. Generated paths stay excluded.
    for (_, path, text) in pending {
        if budget == 0 {
            truncated = true;
            break;
        }
        if !path.starts_with(root) || is_generated_path(&path, root) {
            continue;
        }
        let relative = path
            .strip_prefix(root)
            .unwrap_or(&path)
            .to_string_lossy()
            .replace('\\', "/");
        if let Some(file) = scan_text(
            &path,
            relative,
            &text,
            query,
            case_sensitive,
            &mut budget,
            &mut truncated,
        ) {
            out.push(file);
        }
    }

    out.sort_by(|a, b| a.relative.to_lowercase().cmp(&b.relative.to_lowercase()));
    (out, truncated)
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::path::PathBuf;
    use std::sync::atomic::{AtomicUsize, Ordering};

    static COUNTER: AtomicUsize = AtomicUsize::new(0);

    fn scratch(name: &str) -> PathBuf {
        let dir = std::env::temp_dir().join(format!(
            "rstudio-find-{}-{}-{}",
            std::process::id(),
            COUNTER.fetch_add(1, Ordering::SeqCst),
            name
        ));
        let _ = fs::remove_dir_all(&dir);
        fs::create_dir_all(&dir).unwrap();
        dir
    }

    #[test]
    fn searches_saved_buffers_and_skips_generated_and_binary_files() {
        let root = scratch("project");
        fs::create_dir_all(root.join("src")).unwrap();
        fs::create_dir_all(root.join("build")).unwrap();
        fs::write(root.join("src/Saved.java"), "class Saved { String s = \"needleSaved\"; }\n").unwrap();
        fs::write(root.join("src/Buffer.java"), "class Buffer { String s = \"needleOnDisk\"; }\n").unwrap();
        fs::write(root.join("build/Gen.java"), "needleGenerated\n").unwrap();
        fs::write(root.join("src/blob.bin"), b"needleBinary\0tail").unwrap();
        fs::write(root.join("src/Unicode.java"), "// héllo 🌍\nneedleUnicode\n").unwrap();

        let buffer_path = root.join("src/Buffer.java");
        let buffer_text = "class Buffer { String s = \"needleUnsaved\"; }\n".to_string();
        let (files, truncated) = search_project(
            &root,
            &[(buffer_path, buffer_text)],
            "needle",
            true,
        );
        assert!(!truncated);
        let relative: Vec<&str> = files.iter().map(|f| f.relative.as_str()).collect();
        assert_eq!(
            relative,
            vec!["src/Buffer.java", "src/Saved.java", "src/Unicode.java"],
            "build/ and binary files must be excluded, unsaved buffer used once"
        );
        let buffer = &files[0];
        assert_eq!(buffer.matches.len(), 1, "disk and buffer copies must not both appear");
        assert_eq!(buffer.matches[0].line, 1);
        assert!(
            buffer.matches[0].preview.contains("needleUnsaved"),
            "unsaved text missing: {}",
            buffer.matches[0].preview
        );
        let unicode = &files[2].matches[0];
        assert_eq!(unicode.line, 2);
        assert_eq!(unicode.column, 1, "column is per line, not byte based");
        assert_eq!(unicode.length, "needle".chars().count());

        let _ = fs::remove_dir_all(&root);
    }

    #[test]
    fn columns_are_character_offsets_after_unicode_prefixes() {
        let root = scratch("unicode");
        fs::write(root.join("a.txt"), "héllo 🌍 needleHere\n").unwrap();
        let (files, _) = search_project(&root, &[], "needle", true);
        let hit = &files[0].matches[0];
        assert_eq!(hit.column, 9, "é and the emoji each count once");
        assert_eq!(
            hit.preview
                .chars()
                .skip(hit.highlight)
                .take(6)
                .collect::<String>(),
            "needle"
        );
    }

    #[test]
    fn case_sensitive_changes_the_result_set() {
        let root = scratch("case");
        fs::write(root.join("a.txt"), "Needle\nneedle\n").unwrap();
        let (sensitive, _) = search_project(&root, &[], "Needle", true);
        assert_eq!(sensitive[0].matches.len(), 1);
        assert_eq!(sensitive[0].matches[0].line, 1);
        let (insensitive, _) = search_project(&root, &[], "Needle", false);
        assert_eq!(insensitive[0].matches.len(), 2);
        let _ = fs::remove_dir_all(&root);
    }

    #[test]
    fn selection_helpers_flatten_groups_and_wrap() {
        let root = scratch("selection");
        fs::write(root.join("a.txt"), "x x\n").unwrap();
        fs::write(root.join("b.txt"), "x\n").unwrap();
        let (files, _) = search_project(&root, &[], "x", true);
        let mut state = FindInFilesState {
            results: files,
            ..FindInFilesState::default()
        };
        assert_eq!(state.total_matches(), 3);
        assert_eq!(state.selected_hit().unwrap().1, 1);
        state.step(1);
        assert_eq!(state.selected_hit().unwrap().2, 3);
        state.step(-2);
        assert_eq!(state.selected_hit().unwrap().0, root.join("b.txt"));
        let _ = fs::remove_dir_all(&root);
    }

    #[test]
    fn replace_all_respects_case_and_counts_every_hit() {
        let (text, count) = replace_all("Needle needle NEEDLE", "needle", "pin", false);
        assert_eq!(count, 3);
        assert_eq!(text, "pin pin pin");

        let (text, count) = replace_all("Needle needle", "needle", "pin", true);
        assert_eq!(count, 1);
        assert_eq!(text, "Needle pin");
    }

    #[test]
    fn replace_all_is_character_safe() {
        let (text, count) = replace_all("héllo 🌍 needle", "needle", "pin", true);
        assert_eq!(count, 1);
        assert_eq!(text, "héllo 🌍 pin");
    }

    #[test]
    fn preview_pairs_changed_lines() {
        let preview = preview_replace(
            Path::new("C:/p/a.kt"),
            "a.kt".to_string(),
            "one\nneedle two\nthree\nneedle four\n",
            "needle",
            "pin",
            true,
        )
        .unwrap();
        assert_eq!(preview.occurrences, 2);
        assert_eq!(preview.lines.len(), 2);
        assert_eq!(preview.lines[0].line, 2);
        assert_eq!(preview.lines[0].old, "needle two");
        assert_eq!(preview.lines[0].new, "pin two");
    }

    #[test]
    fn preview_is_none_without_matches_and_empty_for_multiline_replacements() {
        assert!(preview_replace(
            Path::new("C:/p/a.kt"),
            "a.kt".to_string(),
            "nothing here",
            "needle",
            "pin",
            true,
        )
        .is_none());

        let preview = preview_replace(
            Path::new("C:/p/a.kt"),
            "a.kt".to_string(),
            "a needle b",
            "needle",
            "x\ny",
            true,
        )
        .unwrap();
        assert_eq!(preview.occurrences, 1);
        assert!(preview.lines.is_empty(), "line pairing is not defined across a split");
    }
}
