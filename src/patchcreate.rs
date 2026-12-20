//! Git patch creation: export a multi-file change as a unified diff and
//! verify that the patch applies to a clean sibling checkout.
//!
//! `diff` renders one `--- a/<path>` / `+++ b/<path>` section per changed
//! file with standard `@@ -start,count +start,count @@` hunks and three lines
//! of context. `apply` replays the first file's hunks against clean text,
//! `validate` checks that every hunk header agrees with its body, and
//! `stats` / `summary` size a patch up.
//!
//! Text is handled as a sequence of lines: line endings are normalized to
//! `\n`, and a trailing newline present in the input text is preserved.

/// Lines of unchanged context kept on each side of a hunk.
const CONTEXT: usize = 3;

/// One file's before/after content in a multi-file change.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct FileChange {
    pub path: String,
    pub before: String,
    pub after: String,
}

/// One line of a hunk body.
#[derive(Debug, Clone, PartialEq, Eq)]
enum HunkLine {
    Context(String),
    Remove(String),
    Add(String),
}

/// One `@@` hunk with its declared ranges.
#[derive(Debug, Clone, PartialEq, Eq)]
struct Hunk {
    old_start: usize,
    old_count: usize,
    new_start: usize,
    new_count: usize,
    lines: Vec<HunkLine>,
}

/// One file section of a patch.
#[derive(Debug, Clone, PartialEq, Eq)]
struct FilePatch {
    old_path: String,
    new_path: String,
    hunks: Vec<Hunk>,
}

/// Render `changes` as one unified-diff section per changed file.
///
/// Files whose before and after text are equal produce no section, matching
/// what `git diff` does for untouched files.
pub fn diff(changes: &[FileChange]) -> String {
    let mut patch = String::new();
    for change in changes {
        let hunks = build_hunks(&line_changes(&change.before, &change.after));
        if hunks.is_empty() {
            continue;
        }
        patch.push_str(&format!("--- a/{}\n+++ b/{}\n", change.path, change.path));
        for hunk in &hunks {
            patch.push_str(&render_hunk(hunk));
        }
    }
    patch
}

/// Apply the first file section of `patch` to `text`.
///
/// Returns `None` when the patch is malformed or a hunk does not fit the text.
/// Hunks are matched at their expected line first; a drifted checkout is still
/// accepted when the old lines appear elsewhere (like `patch` offset search).
/// An empty patch leaves `text` unchanged.
pub fn apply(patch: &str, text: &str) -> Option<String> {
    let files = parse(patch).ok()?;
    let Some(file) = files.first() else {
        return Some(text.to_string());
    };
    apply_file(file, text)
}

/// Apply every file section of `patch` to `files` (path -> clean text).
///
/// Returns the updated list in the input order, or `None` when a section has
/// no matching file or a hunk does not fit. Paths compare with `/`
/// separators, so a Windows path from the caller matches the patch header.
pub fn apply_all(patch: &str, files: &[(String, String)]) -> Option<Vec<(String, String)>> {
    let parsed = parse(patch).ok()?;
    let mut result: Vec<(String, String)> = files.to_vec();
    for file in &parsed {
        let index = result
            .iter()
            .position(|(path, _)| normalize_path(path) == file.new_path)?;
        result[index].1 = apply_file(file, &result[index].1)?;
    }
    Some(result)
}

/// Paths of the files a patch touches, in section order (`b/` prefix gone).
pub fn paths(patch: &str) -> Vec<String> {
    parse(patch)
        .map(|files| files.into_iter().map(|file| file.new_path).collect())
        .unwrap_or_default()
}

/// One file section against its clean text.
fn apply_file(file: &FilePatch, text: &str) -> Option<String> {
    let mut lines: Vec<String> = split_lines(text)
        .iter()
        .map(|line| line.to_string())
        .collect();
    let mut shift: isize = 0;
    for hunk in &file.hunks {
        let old = old_lines(hunk);
        let new = new_lines(hunk);
        // A zero-length old range points at the line before the insertion.
        let base = if hunk.old_count == 0 {
            hunk.old_start
        } else {
            hunk.old_start.saturating_sub(1)
        };
        let expected = base as isize + shift;
        if expected < 0 {
            return None;
        }
        let at = locate(&lines, &old, expected as usize)?;
        lines.splice(at..at + old.len(), new.iter().map(|line| line.to_string()));
        // Where the next hunk's original line numbers now sit in the text.
        shift = at as isize - base as isize + new.len() as isize - old.len() as isize;
    }
    Some(join_lines(&lines, text.ends_with('\n')))
}

/// Slash-separated path without a leading `./`.
fn normalize_path(path: &str) -> String {
    path.replace('\\', "/")
        .trim_start_matches("./")
        .to_string()
}

/// Count added and removed body lines in `patch`.
pub fn stats(patch: &str) -> (usize, usize) {
    match parse(patch) {
        Ok(files) => {
            let mut added = 0;
            let mut removed = 0;
            for hunk in files.iter().flat_map(|file| &file.hunks) {
                for line in &hunk.lines {
                    match line {
                        HunkLine::Add(_) => added += 1,
                        HunkLine::Remove(_) => removed += 1,
                        HunkLine::Context(_) => {}
                    }
                }
            }
            (added, removed)
        }
        // Still report something useful for a patch that does not parse.
        Err(_) => loose_stats(patch),
    }
}

/// Check that every hunk has file headers and body lines matching its counts.
pub fn validate(patch: &str) -> Result<(), String> {
    for file in parse(patch)? {
        if file.old_path.is_empty() || file.new_path.is_empty() {
            return Err("file header has an empty path".to_string());
        }
    }
    Ok(())
}

/// One-line report such as `2 file(s), +5 -2`.
pub fn summary(patch: &str) -> String {
    let files = match parse(patch) {
        Ok(files) => files.len(),
        Err(_) => patch
            .lines()
            .filter(|line| line.starts_with("--- "))
            .count(),
    };
    let (added, removed) = stats(patch);
    format!("{files} file(s), +{added} -{removed}")
}

/// Split text into lines, dropping the terminator.
fn split_lines(text: &str) -> Vec<&str> {
    text.lines().collect()
}

/// Join lines back, restoring the trailing newline when the input had one.
fn join_lines(lines: &[String], trailing_newline: bool) -> String {
    let mut out = lines.join("\n");
    if trailing_newline && !out.is_empty() {
        out.push('\n');
    }
    out
}

/// Line-level edit script from `before` to `after`.
///
/// The common prefix and suffix are trimmed before the LCS so a small edit in
/// a large file stays cheap in memory.
fn line_changes(before: &str, after: &str) -> Vec<HunkLine> {
    let old = split_lines(before);
    let new = split_lines(after);

    let mut prefix = 0;
    while prefix < old.len() && prefix < new.len() && old[prefix] == new[prefix] {
        prefix += 1;
    }
    let mut suffix = 0;
    while suffix < old.len() - prefix
        && suffix < new.len() - prefix
        && old[old.len() - 1 - suffix] == new[new.len() - 1 - suffix]
    {
        suffix += 1;
    }

    let mut lines = Vec::with_capacity(old.len().max(new.len()));
    for line in &old[..prefix] {
        lines.push(HunkLine::Context(line.to_string()));
    }
    lines.extend(middle_changes(
        &old[prefix..old.len() - suffix],
        &new[prefix..new.len() - suffix],
    ));
    for line in &old[old.len() - suffix..] {
        lines.push(HunkLine::Context(line.to_string()));
    }
    lines
}

/// Edit script for the trimmed middle, driven by a plain LCS.
fn middle_changes(old: &[&str], new: &[&str]) -> Vec<HunkLine> {
    let lcs = lcs_table(old, new);
    let mut lines = Vec::new();
    let (mut i, mut j) = (0, 0);
    while i < old.len() && j < new.len() {
        if old[i] == new[j] {
            lines.push(HunkLine::Context(old[i].to_string()));
            i += 1;
            j += 1;
        } else if lcs[i + 1][j] >= lcs[i][j + 1] {
            // Tie goes to Remove so a replaced line reads as - then +.
            lines.push(HunkLine::Remove(old[i].to_string()));
            i += 1;
        } else {
            lines.push(HunkLine::Add(new[j].to_string()));
            j += 1;
        }
    }
    for line in &old[i..] {
        lines.push(HunkLine::Remove(line.to_string()));
    }
    for line in &new[j..] {
        lines.push(HunkLine::Add(line.to_string()));
    }
    lines
}

/// Longest-common-subsequence lengths for every suffix pair.
fn lcs_table(old: &[&str], new: &[&str]) -> Vec<Vec<usize>> {
    let mut table = vec![vec![0usize; new.len() + 1]; old.len() + 1];
    for i in (0..old.len()).rev() {
        for j in (0..new.len()).rev() {
            table[i][j] = if old[i] == new[j] {
                table[i + 1][j + 1] + 1
            } else {
                table[i + 1][j].max(table[i][j + 1])
            };
        }
    }
    table
}

/// Group changed lines into hunks, keeping [`CONTEXT`] lines around each.
fn build_hunks(lines: &[HunkLine]) -> Vec<Hunk> {
    let changed: Vec<usize> = lines
        .iter()
        .enumerate()
        .filter(|(_, line)| !matches!(line, HunkLine::Context(_)))
        .map(|(index, _)| index)
        .collect();
    let Some(&first) = changed.first() else {
        return Vec::new();
    };

    let mut ranges = Vec::new();
    let mut start = first.saturating_sub(CONTEXT);
    let mut end = (first + CONTEXT).min(lines.len() - 1);
    for &index in &changed[1..] {
        let next_start = index.saturating_sub(CONTEXT);
        let next_end = (index + CONTEXT).min(lines.len() - 1);
        if next_start <= end + 1 {
            // Close enough that separate hunks would only repeat context.
            end = next_end;
        } else {
            ranges.push((start, end));
            start = next_start;
            end = next_end;
        }
    }
    ranges.push((start, end));

    let mut hunks = Vec::new();
    for (start, end) in ranges {
        let old_before = count_old(&lines[..start]);
        let new_before = count_new(&lines[..start]);
        hunks.push(build_hunk(&lines[start..=end], old_before, new_before));
    }
    hunks
}

fn count_old(lines: &[HunkLine]) -> usize {
    lines
        .iter()
        .filter(|line| matches!(line, HunkLine::Context(_) | HunkLine::Remove(_)))
        .count()
}

fn count_new(lines: &[HunkLine]) -> usize {
    lines
        .iter()
        .filter(|line| matches!(line, HunkLine::Context(_) | HunkLine::Add(_)))
        .count()
}

fn build_hunk(lines: &[HunkLine], old_before: usize, new_before: usize) -> Hunk {
    let old_count = count_old(lines);
    let new_count = count_new(lines);
    Hunk {
        // A zero-length range points at the line before the hunk.
        old_start: if old_count == 0 {
            old_before
        } else {
            old_before + 1
        },
        old_count,
        new_start: if new_count == 0 {
            new_before
        } else {
            new_before + 1
        },
        new_count,
        lines: lines.to_vec(),
    }
}

fn render_hunk(hunk: &Hunk) -> String {
    let mut out = format!(
        "@@ -{},{} +{},{} @@\n",
        hunk.old_start, hunk.old_count, hunk.new_start, hunk.new_count
    );
    for line in &hunk.lines {
        match line {
            HunkLine::Context(text) => {
                out.push(' ');
                out.push_str(text);
            }
            HunkLine::Remove(text) => {
                out.push('-');
                out.push_str(text);
            }
            HunkLine::Add(text) => {
                out.push('+');
                out.push_str(text);
            }
        }
        out.push('\n');
    }
    out
}

fn old_lines(hunk: &Hunk) -> Vec<&str> {
    hunk.lines
        .iter()
        .filter_map(|line| match line {
            HunkLine::Context(text) | HunkLine::Remove(text) => Some(text.as_str()),
            HunkLine::Add(_) => None,
        })
        .collect()
}

fn new_lines(hunk: &Hunk) -> Vec<&str> {
    hunk.lines
        .iter()
        .filter_map(|line| match line {
            HunkLine::Context(text) | HunkLine::Add(text) => Some(text.as_str()),
            HunkLine::Remove(_) => None,
        })
        .collect()
}

/// Find where `old` sits in `lines`, preferring the expected position.
fn locate(lines: &[String], old: &[&str], expected: usize) -> Option<usize> {
    if old.is_empty() {
        return Some(expected.min(lines.len()));
    }
    if matches_at(lines, old, expected) {
        return Some(expected);
    }
    // A clean checkout can still drift by a line or two, so fall back to a
    // search instead of rejecting the whole patch.
    (0..=lines.len().saturating_sub(old.len()))
        .find(|&start| start != expected && matches_at(lines, old, start))
}

fn matches_at(lines: &[String], old: &[&str], start: usize) -> bool {
    start + old.len() <= lines.len()
        && lines[start..start + old.len()]
            .iter()
            .zip(old)
            .all(|(line, want)| line == want)
}

/// Parse a unified diff into file sections.
fn parse(patch: &str) -> Result<Vec<FilePatch>, String> {
    let lines: Vec<&str> = patch.lines().collect();
    let mut files = Vec::new();
    let mut index = 0;
    while index < lines.len() {
        let line = lines[index];
        if line.is_empty() {
            index += 1;
            continue;
        }
        let Some(old_path) = line.strip_prefix("--- ") else {
            return Err(format!("expected file header, found: {line}"));
        };
        index += 1;
        let new_line = lines
            .get(index)
            .ok_or("file header is missing its +++ line")?;
        let Some(new_path) = new_line.strip_prefix("+++ ") else {
            return Err("file header is missing its +++ line".to_string());
        };
        index += 1;

        let mut hunks = Vec::new();
        while index < lines.len() && lines[index].starts_with("@@") {
            let (hunk, next) = parse_hunk(&lines, index)?;
            hunks.push(hunk);
            index = next;
        }
        files.push(FilePatch {
            old_path: header_path(old_path, "a/"),
            new_path: header_path(new_path, "b/"),
            hunks,
        });
    }
    Ok(files)
}

fn header_path(header: &str, prefix: &str) -> String {
    header.strip_prefix(prefix).unwrap_or(header).to_string()
}

fn parse_hunk(lines: &[&str], index: usize) -> Result<(Hunk, usize), String> {
    let header = lines[index];
    let (old_start, old_count, new_start, new_count) = parse_hunk_header(header)?;

    let mut body = Vec::new();
    let mut old_left = old_count;
    let mut new_left = new_count;
    let mut next = index + 1;
    while old_left > 0 || new_left > 0 {
        let line = lines
            .get(next)
            .ok_or("hunk body is shorter than its header counts")?;
        next += 1;
        let Some(marker) = line.chars().next() else {
            return Err("hunk body has an empty line".to_string());
        };
        let text = line[marker.len_utf8()..].to_string();
        match marker {
            ' ' => {
                old_left = old_left
                    .checked_sub(1)
                    .ok_or("hunk body has more old lines than declared")?;
                new_left = new_left
                    .checked_sub(1)
                    .ok_or("hunk body has more new lines than declared")?;
                body.push(HunkLine::Context(text));
            }
            '-' => {
                old_left = old_left
                    .checked_sub(1)
                    .ok_or("hunk body has more old lines than declared")?;
                body.push(HunkLine::Remove(text));
            }
            '+' => {
                new_left = new_left
                    .checked_sub(1)
                    .ok_or("hunk body has more new lines than declared")?;
                body.push(HunkLine::Add(text));
            }
            _ => return Err(format!("bad hunk body line: {line}")),
        }
    }

    // A line that still looks like body content means the header undercounted.
    if let Some(line) = lines.get(next) {
        let extra = line.starts_with(' ')
            || line.starts_with('+')
            || (line.starts_with('-') && !line.starts_with("--- "));
        if extra {
            return Err("hunk body is longer than its header counts".to_string());
        }
    }

    Ok((
        Hunk {
            old_start,
            old_count,
            new_start,
            new_count,
            lines: body,
        },
        next,
    ))
}

fn parse_hunk_header(line: &str) -> Result<(usize, usize, usize, usize), String> {
    let rest = line
        .strip_prefix("@@ -")
        .ok_or_else(|| format!("bad hunk header: {line}"))?;
    let end = rest
        .find(" @@")
        .ok_or_else(|| format!("bad hunk header: {line}"))?;
    let mut parts = rest[..end].split_whitespace();
    let old = parts
        .next()
        .ok_or_else(|| format!("bad hunk header: {line}"))?;
    let new = parts
        .next()
        .ok_or_else(|| format!("bad hunk header: {line}"))?;
    let new = new
        .strip_prefix('+')
        .ok_or_else(|| format!("bad hunk header: {line}"))?;
    if parts.next().is_some() {
        return Err(format!("bad hunk header: {line}"));
    }
    let (old_start, old_count) = parse_range(old).map_err(|_| format!("bad hunk header: {line}"))?;
    let (new_start, new_count) = parse_range(new).map_err(|_| format!("bad hunk header: {line}"))?;
    Ok((old_start, old_count, new_start, new_count))
}

/// `start` means one line, `start,count` means `count` lines.
fn parse_range(range: &str) -> Result<(usize, usize), ()> {
    match range.split_once(',') {
        Some((start, count)) => Ok((
            start.parse().map_err(|_| ())?,
            count.parse().map_err(|_| ())?,
        )),
        None => Ok((range.parse().map_err(|_| ())?, 1)),
    }
}

/// Best-effort counts for a patch that does not fully parse.
fn loose_stats(patch: &str) -> (usize, usize) {
    let mut in_hunk = false;
    let mut added = 0;
    let mut removed = 0;
    for line in patch.lines() {
        if line.starts_with("@@") {
            in_hunk = true;
        } else if line.starts_with("--- ") || line.starts_with("+++ ") {
            in_hunk = false;
        } else if in_hunk {
            if line.starts_with('+') {
                added += 1;
            } else if line.starts_with('-') {
                removed += 1;
            }
        }
    }
    (added, removed)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn change(path: &str, before: &str, after: &str) -> FileChange {
        FileChange {
            path: path.to_string(),
            before: before.to_string(),
            after: after.to_string(),
        }
    }

    fn two_file_patch() -> String {
        diff(&[
            change("a.txt", "a\n", "b\n"),
            change("b.txt", "x\ny\n", "x\nz\n"),
        ])
    }

    #[test]
    fn diff_one_file() {
        let patch = diff(&[change(
            "app/src/Main.kt",
            "one\ntwo\nthree\n",
            "one\nTWO\nthree\n",
        )]);
        assert_eq!(
            patch,
            "--- a/app/src/Main.kt\n+++ b/app/src/Main.kt\n@@ -1,3 +1,3 @@\n one\n-two\n+TWO\n three\n"
        );
    }

    #[test]
    fn diff_two_files() {
        assert_eq!(
            two_file_patch(),
            "--- a/a.txt\n+++ b/a.txt\n@@ -1,1 +1,1 @@\n-a\n+b\n\
             --- a/b.txt\n+++ b/b.txt\n@@ -1,2 +1,2 @@\n x\n-y\n+z\n"
        );
    }

    #[test]
    fn apply_roundtrip() {
        let before: String = (1..=20).map(|n| format!("line {n}\n")).collect();
        let after = before
            .replace("line 3\n", "line three\n")
            .replace("line 16\n", "line sixteen\n");
        let patch = diff(&[change("big.txt", &before, &after)]);
        assert_eq!(patch.matches("@@ ").count(), 2);
        assert_eq!(apply(&patch, &before), Some(after));
    }

    #[test]
    fn apply_mismatch_is_none() {
        let patch = diff(&[change("x.txt", "one\ntwo\n", "one\nTWO\n")]);
        assert_eq!(apply(&patch, "totally\ndifferent\n"), None);
        assert_eq!(apply(&patch, "one\ntwo\n"), Some("one\nTWO\n".to_string()));
        assert_eq!(apply("not a patch", "one\n"), None);
    }

    #[test]
    fn stats_counts_body_lines() {
        assert_eq!(stats(&two_file_patch()), (2, 2));
        assert_eq!(stats(""), (0, 0));
    }

    #[test]
    fn validate_accepts_good_patch() {
        assert_eq!(validate(&two_file_patch()), Ok(()));
    }

    #[test]
    fn validate_rejects_bad_counts() {
        // Header claims two old lines but the body only removes one.
        let short = "--- a/x\n+++ b/x\n@@ -1,2 +1,1 @@\n-a\n+b\n";
        assert!(validate(short).is_err());
        // Body has one more added line than the header declares.
        let long = "--- a/x\n+++ b/x\n@@ -1,1 +1,1 @@\n-a\n+b\n+c\n";
        assert!(validate(long).is_err());
        // Hunk without file headers.
        assert!(validate("@@ -1,1 +1,1 @@\n-a\n+b\n").is_err());
    }

    #[test]
    fn summary_reports_files_and_lines() {
        assert_eq!(summary(&two_file_patch()), "2 file(s), +2 -2");
    }

    #[test]
    fn empty_patch_is_a_no_op() {
        let patch = diff(&[]);
        assert_eq!(patch, "");
        assert_eq!(apply(&patch, "hello\n"), Some("hello\n".to_string()));
        assert_eq!(stats(&patch), (0, 0));
        assert_eq!(validate(&patch), Ok(()));
        assert_eq!(summary(&patch), "0 file(s), +0 -0");
        // Unchanged files are not exported at all.
        assert_eq!(diff(&[change("same.txt", "same\n", "same\n")]), "");
    }

    #[test]
    fn apply_all_replays_every_file() {
        let patch = two_file_patch();
        let files = vec![
            ("b.txt".to_string(), "x\ny\n".to_string()),
            ("a.txt".to_string(), "a\n".to_string()),
        ];
        let applied = apply_all(&patch, &files).unwrap();
        assert_eq!(applied[0], ("b.txt".to_string(), "x\nz\n".to_string()));
        assert_eq!(applied[1], ("a.txt".to_string(), "b\n".to_string()));
    }

    #[test]
    fn apply_all_normalizes_windows_paths() {
        let patch = diff(&[change("src/Main.kt", "one\n", "two\n")]);
        let files = vec![(r"src\Main.kt".to_string(), "one\n".to_string())];
        assert_eq!(
            apply_all(&patch, &files),
            Some(vec![(r"src\Main.kt".to_string(), "two\n".to_string())])
        );
    }

    #[test]
    fn apply_all_missing_file_is_none() {
        let patch = two_file_patch();
        let files = vec![("a.txt".to_string(), "a\n".to_string())];
        assert_eq!(apply_all(&patch, &files), None);
    }

    #[test]
    fn apply_all_mismatch_is_none() {
        let patch = diff(&[change("a.txt", "one\ntwo\n", "one\nTWO\n")]);
        let files = vec![("a.txt".to_string(), "totally\ndifferent\n".to_string())];
        assert_eq!(apply_all(&patch, &files), None);
    }

    #[test]
    fn apply_all_empty_patch_keeps_input() {
        let files = vec![("a.txt".to_string(), "a\n".to_string())];
        assert_eq!(apply_all("", &files), Some(files));
    }

    #[test]
    fn paths_lists_each_section() {
        assert_eq!(paths(&two_file_patch()), vec!["a.txt", "b.txt"]);
        assert!(paths("").is_empty());
        assert!(paths("not a patch").is_empty());
    }

    #[test]
    fn apply_still_uses_only_the_first_file() {
        assert_eq!(apply(&two_file_patch(), "a\n"), Some("b\n".to_string()));
    }
}
