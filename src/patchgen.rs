//! Git patch creation: turn before/after file contents into a unified diff
//! that `git apply` accepts (catalog RS-682).
//!
//! Parsing and applying patch text already exist elsewhere in the tree; this
//! module produces it. It never hashes blobs, so the optional
//! `index <old>..<new>` line only appears when the caller supplies object ids.
//!
//! # Output format
//!
//! One section per [`FileChange`]:
//!
//! ```text
//! diff --git a/src/lib.rs b/src/lib.rs
//! index 1234567..89abcde 100644
//! --- a/src/lib.rs
//! +++ b/src/lib.rs
//! @@ -1,3 +1,3 @@
//!  fn main() {
//! -    old();
//! +    new();
//!  }
//! ```
//!
//! - Header paths keep Git's `a/` and `b/` prefixes and are C-quoted the way
//!   Git quotes them when a path holds a tab, quote, backslash, control byte
//!   or a byte outside printable ASCII (see [`quote_path`]).
//! - `new file mode` / `deleted file mode` describe added and removed files;
//!   `old mode` / `new mode` appear when both sides exist and the mode
//!   changed.
//! - A rename keeps both paths: `rename from old` / `rename to new`, plus
//!   `similarity index 100%` when the content is unchanged.
//! - `--- /dev/null` marks a new file and `+++ /dev/null` a deleted one.
//! - `@@ -old_start,old_count +new_start,new_count @@` derives every number
//!   from the edit script. A count of one is omitted (`@@ -1 +1 @@`), and an
//!   empty side keeps `,0` (`@@ -0,0 +1,2 @@`).
//! - Body lines start with ` `, `+` or `-`. A line without a trailing newline
//!   is followed by `\ No newline at end of file`.
//! - Content with a NUL byte is binary and is reported as
//!   `Binary files a/x and b/x differ` instead of a hunk.
//!
//! Text splits on `\n` only, so CRLF keeps its `\r` as line content and a
//! hunk round-trips byte for byte. Malformed input cannot panic: matching is
//! an LCS over a capped table, and oversized inputs fall back to one
//! replaced block.

/// File mode for a regular, non-executable file.
pub const MODE_FILE: u32 = 0o100644;
/// File mode for an executable file.
pub const MODE_EXECUTABLE: u32 = 0o100755;
/// File mode for a symbolic link.
pub const MODE_SYMLINK: u32 = 0o120000;
/// Context lines kept around each change, matching Git's default.
pub const DEFAULT_CONTEXT: usize = 3;

/// Upper bound for the LCS table in cells; larger inputs become one block.
const MAX_LCS_CELLS: usize = 4_000_000;
/// Git inspects only the start of a blob for a NUL when deciding binary.
const BINARY_SNIFF_BYTES: usize = 8000;

// ---------------------------------------------------------------------------
// Change model
// ---------------------------------------------------------------------------

/// One file's change: where it was, where it went and the two contents.
///
/// `old_path == None` means the file is new and `new_path == None` means it
/// was deleted; both are set for a modification or a rename. `before` and
/// `after` are the full file texts, not lines of a hunk.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct FileChange {
    /// Path in the pre-change tree; `None` for a new file.
    pub old_path: Option<String>,
    /// Path in the post-change tree; `None` for a deleted file.
    pub new_path: Option<String>,
    /// Mode before the change (`0o100644`, ...), when known.
    pub old_mode: Option<u32>,
    /// Mode after the change, when known.
    pub new_mode: Option<u32>,
    /// Full old content (empty for a new file).
    pub before: String,
    /// Full new content (empty for a deleted file).
    pub after: String,
}

impl FileChange {
    /// A modified file that keeps its path.
    pub fn modify(
        path: impl Into<String>,
        before: impl Into<String>,
        after: impl Into<String>,
    ) -> Self {
        let path = path.into();
        Self {
            old_path: Some(path.clone()),
            new_path: Some(path),
            old_mode: None,
            new_mode: None,
            before: before.into(),
            after: after.into(),
        }
    }

    /// A new file: the old side renders as `/dev/null`.
    pub fn add(path: impl Into<String>, after: impl Into<String>) -> Self {
        Self {
            old_path: None,
            new_path: Some(path.into()),
            old_mode: None,
            new_mode: None,
            before: String::new(),
            after: after.into(),
        }
    }

    /// A deleted file: the new side renders as `/dev/null`.
    pub fn delete(path: impl Into<String>, before: impl Into<String>) -> Self {
        Self {
            old_path: Some(path.into()),
            new_path: None,
            old_mode: None,
            new_mode: None,
            before: before.into(),
            after: String::new(),
        }
    }

    /// A rename that may also change the content.
    pub fn rename(
        old_path: impl Into<String>,
        new_path: impl Into<String>,
        before: impl Into<String>,
        after: impl Into<String>,
    ) -> Self {
        Self {
            old_path: Some(old_path.into()),
            new_path: Some(new_path.into()),
            old_mode: None,
            new_mode: None,
            before: before.into(),
            after: after.into(),
        }
    }

    /// Attach the file modes Git prints (`0o100644`, `0o100755`, ...).
    pub fn with_modes(mut self, old_mode: u32, new_mode: u32) -> Self {
        self.old_mode = Some(old_mode);
        self.new_mode = Some(new_mode);
        self
    }

    /// The path shown in the `diff --git` header (the new one when present).
    pub fn display_path(&self) -> &str {
        self.new_path
            .as_deref()
            .or(self.old_path.as_deref())
            .unwrap_or("")
    }

    /// True when either side contains a NUL byte in the sniffed prefix.
    pub fn is_binary(&self) -> bool {
        is_binary(&self.before) || is_binary(&self.after)
    }

    /// The contents as the patch sees them: a new file has no old side and a
    /// deleted file has no new side, whatever the caller stored.
    fn sides(&self) -> (&str, &str) {
        let before = if self.old_path.is_none() {
            ""
        } else {
            &self.before
        };
        let after = if self.new_path.is_none() {
            ""
        } else {
            &self.after
        };
        (before, after)
    }
}

// ---------------------------------------------------------------------------
// Hunk model
// ---------------------------------------------------------------------------

/// Which side of the diff a hunk line belongs to.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum LineKind {
    /// Unchanged line, shown on both sides.
    Context,
    /// Line only in the new content.
    Added,
    /// Line only in the old content.
    Removed,
}

impl LineKind {
    /// The character Git puts before the line (` `, `+` or `-`).
    pub fn marker(self) -> char {
        match self {
            LineKind::Context => ' ',
            LineKind::Added => '+',
            LineKind::Removed => '-',
        }
    }
}

/// One body line of a hunk, without its marker.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct HunkLine {
    pub kind: LineKind,
    /// Line content without the trailing `\n`; a CRLF line keeps its `\r`.
    pub text: String,
    /// False for a final line that has no trailing newline.
    pub terminated: bool,
}

/// One `@@` hunk with Git's numbering.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Hunk {
    /// 1-based first old line, or the insertion point when `old_count == 0`.
    pub old_start: usize,
    /// Number of old lines in the hunk (context plus removed).
    pub old_count: usize,
    /// 1-based first new line, or the insertion point when `new_count == 0`.
    pub new_start: usize,
    /// Number of new lines in the hunk (context plus added).
    pub new_count: usize,
    pub lines: Vec<HunkLine>,
}

impl Hunk {
    /// The `@@ -a,b +c,d @@` line, using Git's count-omission rules.
    pub fn header(&self) -> String {
        format!(
            "@@ -{} +{} @@",
            range_text(self.old_start, self.old_count),
            range_text(self.new_start, self.new_count)
        )
    }

    /// Header plus body, each line ending in `\n`, ready to append to a patch.
    pub fn render(&self) -> String {
        let mut out = self.header();
        out.push('\n');
        for line in &self.lines {
            out.push(line.kind.marker());
            out.push_str(&line.text);
            out.push('\n');
            if !line.terminated {
                out.push_str("\\ No newline at end of file\n");
            }
        }
        out
    }

    /// Number of `+` lines.
    pub fn insertions(&self) -> usize {
        self.lines
            .iter()
            .filter(|line| line.kind == LineKind::Added)
            .count()
    }

    /// Number of `-` lines.
    pub fn deletions(&self) -> usize {
        self.lines
            .iter()
            .filter(|line| line.kind == LineKind::Removed)
            .count()
    }
}

/// `start` alone for one line, `start,count` otherwise; an empty side keeps
/// the `,0` Git prints.
fn range_text(start: usize, count: usize) -> String {
    match count {
        0 => format!("{},0", start),
        1 => format!("{}", start),
        _ => format!("{},{}", start, count),
    }
}

/// Hunks for `before` -> `after` with Git's default three context lines.
pub fn hunks(before: &str, after: &str) -> Vec<Hunk> {
    hunks_with_context(before, after, DEFAULT_CONTEXT)
}

/// Hunks with an explicit context size.
///
/// `context == 0` keeps only changed lines; a very large value returns one
/// hunk covering the whole file. Identical inputs return no hunks.
pub fn hunks_with_context(before: &str, after: &str, context: usize) -> Vec<Hunk> {
    let old = split_lines(before);
    let new = split_lines(after);
    let entries = edit_script(&old, &new);
    build_hunks(&entries, context)
}

// ---------------------------------------------------------------------------
// Line splitting and LCS
// ---------------------------------------------------------------------------

/// One line of file text: content without its `\n`, and whether it had one.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
struct Line<'a> {
    text: &'a str,
    terminated: bool,
}

/// Split on `\n` only. The final line is unterminated when the text does not
/// end with a newline. A CRLF line keeps its `\r` in `text`.
fn split_lines(text: &str) -> Vec<Line<'_>> {
    let mut lines = Vec::new();
    let mut start = 0;
    for (index, byte) in text.bytes().enumerate() {
        if byte == b'\n' {
            lines.push(Line {
                text: &text[start..index],
                terminated: true,
            });
            start = index + 1;
        }
    }
    if start < text.len() {
        lines.push(Line {
            text: &text[start..],
            terminated: false,
        });
    }
    lines
}

/// One step of the edit script.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
struct Entry<'a> {
    kind: LineKind,
    line: Line<'a>,
}

impl<'a> Entry<'a> {
    fn context(line: Line<'a>) -> Self {
        Self {
            kind: LineKind::Context,
            line,
        }
    }

    fn added(line: Line<'a>) -> Self {
        Self {
            kind: LineKind::Added,
            line,
        }
    }

    fn removed(line: Line<'a>) -> Self {
        Self {
            kind: LineKind::Removed,
            line,
        }
    }
}

/// Ordered edit script from `before` to `after`.
///
/// The common prefix and suffix anchor the walk, so the LCS table only covers
/// the edited middle. If that middle is too large the table is skipped and
/// the whole span becomes removals followed by additions.
fn edit_script<'a>(before: &[Line<'a>], after: &[Line<'a>]) -> Vec<Entry<'a>> {
    let mut prefix = 0;
    while prefix < before.len() && prefix < after.len() && before[prefix] == after[prefix] {
        prefix += 1;
    }
    let mut suffix = 0;
    while suffix < before.len() - prefix
        && suffix < after.len() - prefix
        && before[before.len() - 1 - suffix] == after[after.len() - 1 - suffix]
    {
        suffix += 1;
    }

    let middle_old = &before[prefix..before.len() - suffix];
    let middle_new = &after[prefix..after.len() - suffix];

    let mut entries = Vec::with_capacity(before.len().max(after.len()));
    for line in &before[..prefix] {
        entries.push(Entry::context(*line));
    }
    if middle_old.len().saturating_mul(middle_new.len()) > MAX_LCS_CELLS {
        for line in middle_old {
            entries.push(Entry::removed(*line));
        }
        for line in middle_new {
            entries.push(Entry::added(*line));
        }
    } else {
        entries.extend(lcs_middle(middle_old, middle_new));
    }
    for line in &before[before.len() - suffix..] {
        entries.push(Entry::context(*line));
    }
    entries
}

/// LCS over the middle span, walked forward into an edit script.
fn lcs_middle<'a>(old: &[Line<'a>], new: &[Line<'a>]) -> Vec<Entry<'a>> {
    let rows = old.len();
    let cols = new.len();
    if rows == 0 {
        return new.iter().copied().map(Entry::added).collect();
    }
    if cols == 0 {
        return old.iter().copied().map(Entry::removed).collect();
    }

    let width = cols + 1;
    let mut table = vec![0u32; (rows + 1) * width];
    for row in (0..rows).rev() {
        for col in (0..cols).rev() {
            table[row * width + col] = if old[row] == new[col] {
                table[(row + 1) * width + col + 1] + 1
            } else {
                table[(row + 1) * width + col].max(table[row * width + col + 1])
            };
        }
    }

    let mut entries = Vec::with_capacity(rows + cols);
    let (mut row, mut col) = (0, 0);
    while row < rows && col < cols {
        if old[row] == new[col] {
            entries.push(Entry::context(old[row]));
            row += 1;
            col += 1;
        } else if table[(row + 1) * width + col] >= table[row * width + col + 1] {
            entries.push(Entry::removed(old[row]));
            row += 1;
        } else {
            entries.push(Entry::added(new[col]));
            col += 1;
        }
    }
    while row < rows {
        entries.push(Entry::removed(old[row]));
        row += 1;
    }
    while col < cols {
        entries.push(Entry::added(new[col]));
        col += 1;
    }
    entries
}

// ---------------------------------------------------------------------------
// Hunk building
// ---------------------------------------------------------------------------

/// Group changed entries with `context` neighbours; touching ranges merge.
fn build_hunks(entries: &[Entry<'_>], context: usize) -> Vec<Hunk> {
    let changes: Vec<usize> = entries
        .iter()
        .enumerate()
        .filter(|(_, entry)| entry.kind != LineKind::Context)
        .map(|(index, _)| index)
        .collect();
    if changes.is_empty() {
        return Vec::new();
    }

    // old_pos[k] / new_pos[k] count consumed lines before entry k.
    let mut old_pos = Vec::with_capacity(entries.len() + 1);
    let mut new_pos = Vec::with_capacity(entries.len() + 1);
    old_pos.push(0);
    new_pos.push(0);
    for entry in entries {
        let last_old = *old_pos.last().unwrap_or(&0);
        let last_new = *new_pos.last().unwrap_or(&0);
        old_pos.push(last_old + if entry.kind != LineKind::Added { 1 } else { 0 });
        new_pos.push(last_new + if entry.kind != LineKind::Removed { 1 } else { 0 });
    }

    let last_entry = entries.len() - 1;
    let mut ranges = Vec::new();
    let mut start = changes[0].saturating_sub(context);
    let mut end = changes[0].saturating_add(context).min(last_entry);
    for &change in &changes[1..] {
        let next_start = change.saturating_sub(context);
        let next_end = change.saturating_add(context).min(last_entry);
        if next_start <= end.saturating_add(1) {
            end = end.max(next_end);
        } else {
            ranges.push((start, end));
            start = next_start;
            end = next_end;
        }
    }
    ranges.push((start, end));

    ranges
        .into_iter()
        .map(|(start, end)| {
            let old_count = old_pos[end + 1] - old_pos[start];
            let new_count = new_pos[end + 1] - new_pos[start];
            Hunk {
                // An empty side numbers the insertion point, not a line.
                old_start: if old_count == 0 {
                    old_pos[start]
                } else {
                    old_pos[start] + 1
                },
                old_count,
                new_start: if new_count == 0 {
                    new_pos[start]
                } else {
                    new_pos[start] + 1
                },
                new_count,
                lines: entries[start..=end]
                    .iter()
                    .map(|entry| HunkLine {
                        kind: entry.kind,
                        text: entry.line.text.to_string(),
                        terminated: entry.line.terminated,
                    })
                    .collect(),
            }
        })
        .collect()
}

// ---------------------------------------------------------------------------
// Rendering
// ---------------------------------------------------------------------------

/// Render one file section, or `None` when nothing changed (same path, mode
/// and content).
pub fn render_file(change: &FileChange) -> Option<String> {
    render_file_impl(change, None)
}

/// Like [`render_file`], but also emit Git's `index <old>..<new> [mode]`
/// line with caller-supplied abbreviated object ids.
pub fn render_file_with_ids(
    change: &FileChange,
    old_id: &str,
    new_id: &str,
) -> Option<String> {
    render_file_impl(change, Some((old_id, new_id)))
}

/// Render every change in order, skipping sections with no difference.
pub fn render_patch(changes: &[FileChange]) -> String {
    let mut out = String::new();
    for change in changes {
        if let Some(section) = render_file(change) {
            out.push_str(&section);
        }
    }
    out
}

fn render_file_impl(change: &FileChange, ids: Option<(&str, &str)>) -> Option<String> {
    let (before, after) = change.sides();
    let is_add = change.old_path.is_none() && change.new_path.is_some();
    let is_delete = change.new_path.is_none() && change.old_path.is_some();
    if !is_add && !is_delete && (change.old_path.is_none() || change.new_path.is_none()) {
        return None;
    }

    let old_path = change.old_path.as_deref().unwrap_or("");
    let new_path = change.new_path.as_deref().unwrap_or("");
    let renamed = !is_add && !is_delete && old_path != new_path;
    let mode_changed = match (change.old_mode, change.new_mode) {
        (Some(old), Some(new)) => old != new && !is_add && !is_delete,
        _ => false,
    };
    if !is_add && !is_delete && !renamed && !mode_changed && before == after {
        return None;
    }

    // The header names both sides even for an add or a delete.
    let left = if old_path.is_empty() { new_path } else { old_path };
    let right = if new_path.is_empty() { old_path } else { new_path };

    let mut out = String::new();
    out.push_str("diff --git ");
    out.push_str(&quote_path(&format!("a/{}", left)));
    out.push(' ');
    out.push_str(&quote_path(&format!("b/{}", right)));
    out.push('\n');

    if is_add {
        out.push_str(&format!(
            "new file mode {:06o}\n",
            change.new_mode.unwrap_or(MODE_FILE)
        ));
    } else if is_delete {
        out.push_str(&format!(
            "deleted file mode {:06o}\n",
            change.old_mode.unwrap_or(MODE_FILE)
        ));
    } else if mode_changed {
        out.push_str(&format!(
            "old mode {:06o}\n",
            change.old_mode.unwrap_or(MODE_FILE)
        ));
        out.push_str(&format!(
            "new mode {:06o}\n",
            change.new_mode.unwrap_or(MODE_FILE)
        ));
    }

    if renamed {
        if before == after {
            out.push_str("similarity index 100%\n");
        }
        out.push_str(&format!("rename from {}\n", quote_path(old_path)));
        out.push_str(&format!("rename to {}\n", quote_path(new_path)));
    }

    if let Some((old_id, new_id)) = ids {
        let mode = if is_add || is_delete || mode_changed {
            None
        } else {
            change.new_mode
        };
        out.push_str(&index_line(old_id, new_id, mode));
        out.push('\n');
    }

    if is_binary(before) || is_binary(after) {
        let old_label = if is_add {
            "/dev/null".to_string()
        } else {
            quote_path(&format!("a/{}", left))
        };
        let new_label = if is_delete {
            "/dev/null".to_string()
        } else {
            quote_path(&format!("b/{}", right))
        };
        out.push_str(&format!(
            "Binary files {} and {} differ\n",
            old_label, new_label
        ));
        return Some(out);
    }

    let file_hunks = hunks(before, after);
    if file_hunks.is_empty() {
        return Some(out);
    }

    let minus_label = if is_add {
        "/dev/null".to_string()
    } else {
        quote_path(&format!("a/{}", left))
    };
    let plus_label = if is_delete {
        "/dev/null".to_string()
    } else {
        quote_path(&format!("b/{}", right))
    };
    out.push_str(&format!("--- {}\n+++ {}\n", minus_label, plus_label));
    for hunk in &file_hunks {
        out.push_str(&hunk.render());
    }
    Some(out)
}

/// Git's `index` line: `index <old>..<new>` plus the mode when it is known
/// and the mode lines do not already carry it.
pub fn index_line(old_id: &str, new_id: &str, mode: Option<u32>) -> String {
    match mode {
        Some(mode) => format!("index {}..{} {:06o}", old_id, new_id, mode),
        None => format!("index {}..{}", old_id, new_id),
    }
}

/// C-quote a path exactly like Git does with `core.quotePath` at its default.
///
/// Plain printable ASCII (spaces included) is returned unchanged. A path
/// holding `"`, `\`, a control byte or a byte outside 0x20..=0x7e is wrapped
/// in double quotes, with `\a \b \t \n \v \f \r \" \\` escapes and three-digit
/// octal escapes for every other byte (UTF-8 is escaped byte by byte).
pub fn quote_path(path: &str) -> String {
    if !needs_quoting(path) {
        return path.to_string();
    }
    let mut out = String::with_capacity(path.len() + 2);
    out.push('"');
    for &byte in path.as_bytes() {
        match byte {
            b'"' => out.push_str("\\\""),
            b'\\' => out.push_str("\\\\"),
            0x07 => out.push_str("\\a"),
            0x08 => out.push_str("\\b"),
            b'\t' => out.push_str("\\t"),
            b'\n' => out.push_str("\\n"),
            0x0b => out.push_str("\\v"),
            0x0c => out.push_str("\\f"),
            b'\r' => out.push_str("\\r"),
            0x20..=0x7e => out.push(byte as char),
            _ => out.push_str(&format!("\\{:03o}", byte)),
        }
    }
    out.push('"');
    out
}

fn needs_quoting(path: &str) -> bool {
    path.bytes()
        .any(|byte| byte < 0x20 || byte >= 0x7f || byte == b'"' || byte == b'\\')
}

/// Git's binary heuristic: a NUL byte within the first
/// [`BINARY_SNIFF_BYTES`] of content.
pub fn is_binary(text: &str) -> bool {
    text.as_bytes()
        .iter()
        .take(BINARY_SNIFF_BYTES)
        .any(|&byte| byte == 0)
}

// ---------------------------------------------------------------------------
// Statistics
// ---------------------------------------------------------------------------

/// Line totals for a set of changes, in the shape of `git diff --stat`.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct PatchStats {
    /// Files that produce a patch section.
    pub files: usize,
    /// Added lines across every hunk.
    pub insertions: usize,
    /// Removed lines across every hunk.
    pub deletions: usize,
}

/// Count files, insertions and deletions. Binary changes count as a file but
/// contribute no line numbers.
pub fn stats(changes: &[FileChange]) -> PatchStats {
    let mut stats = PatchStats::default();
    for change in changes {
        if render_file(change).is_none() {
            continue;
        }
        stats.files += 1;
        let (before, after) = change.sides();
        for hunk in hunks(before, after) {
            stats.insertions += hunk.insertions();
            stats.deletions += hunk.deletions();
        }
    }
    stats
}

/// One summary line such as `2 files changed, 3 insertions(+), 1 deletion(-)`.
///
/// Returns an empty string when no file changed. Insertions and deletions
/// appear only when non-zero, matching Git's grammar.
pub fn summary(stats: &PatchStats) -> String {
    if stats.files == 0 {
        return String::new();
    }
    let mut parts = vec![format!(
        "{} file{} changed",
        stats.files,
        if stats.files == 1 { "" } else { "s" }
    )];
    if stats.insertions > 0 {
        parts.push(format!(
            "{} insertion{}(+)",
            stats.insertions,
            if stats.insertions == 1 { "" } else { "s" }
        ));
    }
    if stats.deletions > 0 {
        parts.push(format!(
            "{} deletion{}(-)",
            stats.deletions,
            if stats.deletions == 1 { "" } else { "s" }
        ));
    }
    parts.join(", ")
}

// ---------------------------------------------------------------------------
// Tests
// ---------------------------------------------------------------------------

#[cfg(test)]
mod tests {
    use super::*;

    fn hunk_text(hunk: &Hunk, side: LineKind) -> String {
        let mut out = String::new();
        for line in &hunk.lines {
            if line.kind == side || line.kind == LineKind::Context {
                out.push_str(&line.text);
                if line.terminated {
                    out.push('\n');
                }
            }
        }
        out
    }

    fn numbered(changed: &[usize]) -> String {
        (1..=20)
            .map(|line| {
                if changed.contains(&line) {
                    format!("changed {}\n", line)
                } else {
                    format!("line {}\n", line)
                }
            })
            .collect()
    }

    #[test]
    fn modifies_one_line() {
        let change = FileChange::modify(
            "src/main.rs",
            "fn main() {\n    old();\n}\n",
            "fn main() {\n    new();\n}\n",
        );
        let patch = render_file(&change).unwrap();
        assert_eq!(
            patch,
            r#"diff --git a/src/main.rs b/src/main.rs
--- a/src/main.rs
+++ b/src/main.rs
@@ -1,3 +1,3 @@
 fn main() {
-    old();
+    new();
 }
"#
        );
    }

    #[test]
    fn adds_a_file() {
        let change = FileChange::add("hello.txt", "hello\n");
        assert_eq!(
            render_file(&change).unwrap(),
            r#"diff --git a/hello.txt b/hello.txt
new file mode 100644
--- /dev/null
+++ b/hello.txt
@@ -0,0 +1 @@
+hello
"#
        );
    }

    #[test]
    fn deletes_a_file() {
        let change = FileChange::delete("hello.txt", "one\ntwo\n");
        assert_eq!(
            render_file(&change).unwrap(),
            r#"diff --git a/hello.txt b/hello.txt
deleted file mode 100644
--- a/hello.txt
+++ /dev/null
@@ -1,2 +0,0 @@
-one
-two
"#
        );
    }

    #[test]
    fn adds_an_empty_file() {
        let change = FileChange::add("empty.txt", "");
        assert_eq!(
            render_file(&change).unwrap(),
            "diff --git a/empty.txt b/empty.txt\nnew file mode 100644\n"
        );
    }

    #[test]
    fn identical_content_is_not_a_patch() {
        let change = FileChange::modify("same.txt", "same\n", "same\n");
        assert!(render_file(&change).is_none());
    }

    #[test]
    fn mode_only_change_renders_no_hunks() {
        let change = FileChange::modify("run.sh", "#!/bin/sh\n", "#!/bin/sh\n")
            .with_modes(MODE_FILE, MODE_EXECUTABLE);
        assert_eq!(
            render_file(&change).unwrap(),
            "diff --git a/run.sh b/run.sh\nold mode 100644\nnew mode 100755\n"
        );
    }

    #[test]
    fn rename_without_content_change() {
        let change = FileChange::rename("old.txt", "new.txt", "same\n", "same\n");
        assert_eq!(
            render_file(&change).unwrap(),
            r#"diff --git a/old.txt b/new.txt
similarity index 100%
rename from old.txt
rename to new.txt
"#
        );
    }

    #[test]
    fn rename_with_edit_keeps_both_paths() {
        let change = FileChange::rename("old.txt", "new.txt", "one\n", "two\n");
        let patch = render_file(&change).unwrap();
        assert!(patch.starts_with(
            "diff --git a/old.txt b/new.txt\nrename from old.txt\nrename to new.txt\n"
        ));
        assert!(patch.contains("--- a/old.txt\n+++ b/new.txt\n"));
        assert!(patch.contains("-one\n+two\n"));
        assert!(!patch.contains("similarity index"));
    }

    #[test]
    fn index_line_only_when_ids_are_supplied() {
        let change = FileChange::modify("a.txt", "a\n", "b\n");
        assert_eq!(
            render_file_with_ids(&change, "1234567", "89abcde").unwrap(),
            r#"diff --git a/a.txt b/a.txt
index 1234567..89abcde
--- a/a.txt
+++ b/a.txt
@@ -1 +1 @@
-a
+b
"#
        );
        assert_eq!(
            index_line("1234567", "89abcde", Some(MODE_FILE)),
            "index 1234567..89abcde 100644"
        );
        assert_eq!(index_line("1234567", "89abcde", None), "index 1234567..89abcde");
    }

    #[test]
    fn two_distant_changes_make_two_hunks() {
        let before = numbered(&[]);
        let after = numbered(&[2, 18]);
        let hunks = hunks(&before, &after);
        assert_eq!(hunks.len(), 2);
        assert_eq!(hunks[0].header(), "@@ -1,5 +1,5 @@");
        assert_eq!(hunks[1].header(), "@@ -15,6 +15,6 @@");
        assert_eq!(hunks[0].old_count, 5);
        assert_eq!(hunks[1].new_count, 6);
    }

    #[test]
    fn adjacent_changes_share_one_hunk() {
        let before = "a\nb\nc\n";
        let after = "A\nB\nc\n";
        assert_eq!(hunks(&before, &after).len(), 1);
        assert_eq!(hunks_with_context(before, after, 0).len(), 1);
    }

    #[test]
    fn zero_context_keeps_separate_changes_apart() {
        let before = "a\nb\nc\nd\n";
        let after = "A\nb\nc\nD\n";
        let hunks = hunks_with_context(&before, &after, 0);
        assert_eq!(hunks.len(), 2);
        assert_eq!(hunks[0].header(), "@@ -1 +1 @@");
        assert_eq!(hunks[1].header(), "@@ -4 +4 @@");
    }

    #[test]
    fn missing_final_newline_is_annotated() {
        let change = FileChange::modify("f.txt", "a\nb", "a\nc");
        assert_eq!(
            render_file(&change).unwrap(),
            r#"diff --git a/f.txt b/f.txt
--- a/f.txt
+++ b/f.txt
@@ -1,2 +1,2 @@
 a
-b
\ No newline at end of file
+c
\ No newline at end of file
"#
        );
    }

    #[test]
    fn adding_a_final_newline_is_a_change() {
        let hunks = hunks("x\n", "x");
        assert_eq!(hunks.len(), 1);
        assert_eq!(hunks[0].header(), "@@ -1 +1 @@");
        assert_eq!(hunks[0].lines[0].text, "x");
        assert!(hunks[0].lines[0].terminated);
        assert!(!hunks[0].lines[1].terminated);
    }

    #[test]
    fn crlf_is_preserved_as_content() {
        let before = "a\r\nb\r\n";
        let after = "a\r\nc\r\n";
        let hunks = hunks(before, after);
        assert_eq!(hunks.len(), 1);
        assert_eq!(hunks[0].lines[0].text, "a\r");
        assert_eq!(hunks[0].lines[1].text, "b\r");
        assert_eq!(hunks[0].lines[1].kind, LineKind::Removed);
        assert!(hunks[0].render().contains("-b\r\n+c\r\n"));
    }

    #[test]
    fn binary_content_gets_a_notice_instead_of_a_hunk() {
        let change = FileChange::modify("blob.bin", "abc\0def\n", "abc\0xyz\n");
        assert_eq!(
            render_file(&change).unwrap(),
            "diff --git a/blob.bin b/blob.bin\nBinary files a/blob.bin and b/blob.bin differ\n"
        );
        let added = FileChange::add("blob.bin", "\0");
        assert!(render_file(&added)
            .unwrap()
            .contains("Binary files /dev/null and b/blob.bin differ"));
        let deleted = FileChange::delete("blob.bin", "\0");
        assert!(render_file(&deleted)
            .unwrap()
            .contains("Binary files a/blob.bin and /dev/null differ"));
    }

    #[test]
    fn binary_sniff_only_looks_at_the_start() {
        let mut text = "x".repeat(BINARY_SNIFF_BYTES);
        text.push('\0');
        assert!(!is_binary(&text));
        assert!(is_binary("\0early"));
        assert!(!is_binary("plain text"));
    }

    #[test]
    fn quote_path_matches_git_rules() {
        assert_eq!(quote_path("plain/path.rs"), "plain/path.rs");
        assert_eq!(quote_path("with space.txt"), "with space.txt");
        assert_eq!(quote_path("tab\there"), "\"tab\\there\"");
        assert_eq!(quote_path("back\\slash"), "\"back\\\\slash\"");
        assert_eq!(quote_path("quote\"q"), "\"quote\\\"q\"");
        assert_eq!(quote_path("line\nbreak"), "\"line\\nbreak\"");
        assert_eq!(quote_path("é.txt"), "\"\\303\\251.txt\"");
        assert_eq!(quote_path("bell\u{7}"), "\"bell\\a\"");
    }

    #[test]
    fn quoted_paths_appear_in_every_header() {
        let change = FileChange::modify("we\tird.txt", "a\n", "b\n");
        let patch = render_file(&change).unwrap();
        assert!(patch.starts_with("diff --git \"a/we\\tird.txt\" \"b/we\\tird.txt\"\n"));
        assert!(patch.contains("--- \"a/we\\tird.txt\"\n+++ \"b/we\\tird.txt\"\n"));
    }

    #[test]
    fn a_hunk_round_trips_both_sides() {
        let pairs = [
            ("a\nb\nc\n", "a\nB\nc\n"),
            ("x", "x\ny"),
            ("one\ntwo", "one\n2\ntwo\nthree"),
            ("", "\n\n"),
            ("a\r\nb\r\n", "a\r\nc\r\n"),
            ("same\n", "same\n"),
        ];
        for (before, after) in pairs {
            let hunks = hunks_with_context(before, after, usize::MAX);
            if before == after {
                assert!(hunks.is_empty());
                continue;
            }
            let rebuilt_before: String = hunks
                .iter()
                .map(|hunk| hunk_text(hunk, LineKind::Removed))
                .collect();
            let rebuilt_after: String = hunks
                .iter()
                .map(|hunk| hunk_text(hunk, LineKind::Added))
                .collect();
            assert_eq!(rebuilt_before, before);
            assert_eq!(rebuilt_after, after);
        }
    }

    #[test]
    fn stats_and_summary_follow_git_grammar() {
        let changes = vec![
            FileChange::modify("a.txt", "one\n", "two\n"),
            FileChange::add("b.txt", "x\ny\n"),
        ];
        let stats = stats(&changes);
        assert_eq!(stats, PatchStats { files: 2, insertions: 3, deletions: 1 });
        assert_eq!(summary(&stats), "2 files changed, 3 insertions(+), 1 deletion(-)");

        let single = PatchStats { files: 1, insertions: 1, deletions: 0 };
        assert_eq!(summary(&single), "1 file changed, 1 insertion(+)");
        assert_eq!(summary(&PatchStats::default()), "");
    }

    #[test]
    fn render_patch_concatenates_and_skips_no_ops() {
        let changes = vec![
            FileChange::modify("a.txt", "a\n", "b\n"),
            FileChange::modify("same.txt", "s\n", "s\n"),
            FileChange::add("c.txt", "c\n"),
        ];
        let patch = render_patch(&changes);
        assert_eq!(patch.matches("diff --git ").count(), 2);
        assert!(patch.contains("a/a.txt"));
        assert!(patch.contains("b/c.txt"));
        assert!(!patch.contains("same.txt"));
    }

    #[test]
    fn display_path_and_modes() {
        assert_eq!(FileChange::add("new.txt", "x").display_path(), "new.txt");
        let changed = FileChange::modify("m.txt", "a", "b").with_modes(MODE_FILE, MODE_SYMLINK);
        assert_eq!(changed.old_mode, Some(MODE_FILE));
        assert_eq!(changed.new_mode, Some(MODE_SYMLINK));
        assert!(changed.is_binary() == false);
    }

    #[test]
    fn hostile_input_never_panics() {
        let samples = [
            "",
            "\n",
            "\r",
            "\r\n",
            "a",
            "a\r",
            "\u{0}",
            "😀\n😀",
            "a\n\n\nb",
            "\n\n\n",
            "line with \t tab",
            "mixed\r\nline\nend",
        ];
        for before in samples {
            for after in samples {
                let _ = hunks(before, after);
                let _ = hunks_with_context(before, after, 0);
                let _ = hunks_with_context(before, after, usize::MAX);
                let change = FileChange::modify("f", before, after);
                let _ = render_file(&change);
                let _ = render_file_with_ids(&change, "aaa", "bbb");
                let _ = stats(std::slice::from_ref(&change));
            }
        }
        let long = "x".repeat(200_000);
        let _ = hunks(&long, "y");
        let _ = quote_path(&long);
    }
}
