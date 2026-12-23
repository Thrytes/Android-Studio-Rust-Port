//! Partial hunk staging for the commit view.
//!
//! Staging a whole hunk is too coarse when a file mixes unrelated edits: the
//! user wants to commit one fix and leave the rest in the worktree. [`Hunk`]
//! keeps a hunk as its header plus raw body lines, and [`select_lines`] rebuilds
//! it with only the chosen lines, turning dropped removals into context so the
//! resulting patch still applies to the unchanged worktree.
//!
//! Lines keep their leading marker (` `, `+`, `-`) verbatim. Counts are always
//! derived from the markers, never trusted from the input header.

/// One unified-diff hunk: the `@@` header and its body lines with markers.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Hunk {
    pub header: String,
    pub lines: Vec<String>,
}

/// Collect every hunk in a unified diff.
///
/// File headers and anything else before the first `@@` header are ignored.
/// Body lines are bounded by the counts in the header, so a following
/// `---`/`+++` file header is never mistaken for hunk content.
pub fn parse(patch: &str) -> Vec<Hunk> {
    let mut hunks = Vec::new();
    let mut current: Option<(Hunk, usize, usize)> = None;

    for raw in patch.lines() {
        // Patches produced on Windows may keep CRLF endings.
        let line = raw.strip_suffix('\r').unwrap_or(raw);

        if line.starts_with("@@") {
            if let Some((hunk, _, _)) = current.take() {
                hunks.push(hunk);
            }
            if let Some((_, old_count, _, new_count)) = parse_header(line) {
                current = Some((
                    Hunk {
                        header: line.to_string(),
                        lines: Vec::new(),
                    },
                    old_count,
                    new_count,
                ));
            }
            continue;
        }

        let Some((hunk, old_left, new_left)) = current.as_mut() else {
            continue;
        };
        if *old_left == 0 && *new_left == 0 {
            continue;
        }

        match line.chars().next() {
            // "\ No newline at end of file" is a marker, not a body line.
            Some('\\') => {}
            Some(' ') if *old_left > 0 && *new_left > 0 => {
                *old_left -= 1;
                *new_left -= 1;
                hunk.lines.push(line.to_string());
            }
            Some('+') if *new_left > 0 => {
                *new_left -= 1;
                hunk.lines.push(line.to_string());
            }
            Some('-') if *old_left > 0 => {
                *old_left -= 1;
                hunk.lines.push(line.to_string());
            }
            _ => {}
        }
    }

    if let Some((hunk, _, _)) = current {
        hunks.push(hunk);
    }
    hunks
}

/// Keep only `selected` lines, rebuilding the header for the new counts.
///
/// Indices are 0-based within the hunk. Unselected additions disappear because
/// they do not exist in the worktree yet. Unselected removals stay as context:
/// the line is still on disk, and dropping it would make the patch demand a
/// line the file no longer has.
pub fn select_lines(hunk: &Hunk, selected: &[usize]) -> Hunk {
    let mut lines = Vec::new();
    for (index, line) in hunk.lines.iter().enumerate() {
        let keep = selected.contains(&index);
        match line.chars().next() {
            Some('+') if !keep => {}
            Some('-') if !keep => {
                let text = line.get(1..).unwrap_or("");
                lines.push(format!(" {}", text));
            }
            _ => lines.push(line.clone()),
        }
    }
    let (old_count, new_count) = line_counts(&lines);
    Hunk {
        header: header_with_counts(&hunk.header, old_count, new_count),
        lines,
    }
}

/// Render hunks as a patch for one file, ready for `git apply --cached`.
pub fn to_patch(file: &str, hunks: &[Hunk]) -> String {
    let mut patch = format!("--- a/{}\n+++ b/{}\n", file, file);
    for hunk in hunks {
        patch.push_str(&hunk.header);
        patch.push('\n');
        for line in &hunk.lines {
            patch.push_str(line);
            patch.push('\n');
        }
    }
    patch
}

/// Human-readable view: each hunk header followed by `  <marker> <text>`.
pub fn preview(patch: &str) -> Vec<String> {
    let mut out = Vec::new();
    for hunk in parse(patch) {
        out.push(hunk.header);
        for line in &hunk.lines {
            let mut chars = line.chars();
            let marker = chars.next().unwrap_or(' ');
            out.push(format!("  {} {}", marker, chars.as_str()));
        }
    }
    out
}

/// Number of added and removed lines in a hunk.
pub fn count_changes(hunk: &Hunk) -> (usize, usize) {
    let mut added = 0;
    let mut removed = 0;
    for line in &hunk.lines {
        match line.chars().next() {
            Some('+') => added += 1,
            Some('-') => removed += 1,
            _ => {}
        }
    }
    (added, removed)
}

/// Check that every selected index exists and is not a context line.
///
/// Context lines are already in both versions, so staging them is meaningless
/// and usually means the UI passed the wrong index.
pub fn validate_selection(hunk: &Hunk, selected: &[usize]) -> Result<(), String> {
    for &index in selected {
        let line = hunk.lines.get(index).ok_or_else(|| {
            format!(
                "line {} is out of range for a hunk with {} lines",
                index,
                hunk.lines.len()
            )
        })?;
        if line.starts_with(' ') {
            return Err(format!("line {} is context and cannot be staged", index));
        }
    }
    Ok(())
}

/// Shell command that stages a saved patch.
pub fn stage_command(patch_path: &str) -> String {
    format!("git apply --cached \"{}\"", patch_path)
}

/// Process arguments that stage a saved patch, for a caller that spawns Git
/// directly instead of going through a shell.
pub fn stage_args(patch_path: &str) -> Vec<String> {
    vec![
        "apply".to_string(),
        "--cached".to_string(),
        patch_path.to_string(),
    ]
}

/// One file's staged-line selection across its hunks (RS-306).
///
/// The session keeps the parsed hunks and, per hunk, the 0-based indices of
/// the lines to stage. [`Session::patch`] renders only the hunks that have a
/// selection, with unselected removals turned back into context, so the
/// neighboring edits stay in the worktree.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Session {
    file: String,
    hunks: Vec<Hunk>,
    selected: Vec<Vec<usize>>,
}

impl Session {
    /// Parse a unified diff for `file` and start with nothing selected.
    pub fn new(file: &str, patch: &str) -> Session {
        let hunks = parse(patch);
        let selected = vec![Vec::new(); hunks.len()];
        Session {
            file: file.to_string(),
            hunks,
            selected,
        }
    }

    /// Path the patch is written for.
    pub fn file(&self) -> &str {
        &self.file
    }

    /// Every parsed hunk.
    pub fn hunks(&self) -> &[Hunk] {
        &self.hunks
    }

    /// Selected line indices of one hunk.
    pub fn selected(&self, hunk: usize) -> &[usize] {
        self.selected.get(hunk).map(Vec::as_slice).unwrap_or(&[])
    }

    /// Whether a line is selected.
    pub fn is_selected(&self, hunk: usize, line: usize) -> bool {
        self.selected(hunk).contains(&line)
    }

    /// Select or deselect one line; returns its new state.
    ///
    /// Context lines and out-of-range indices are errors: context is already
    /// in both versions, so staging it is meaningless.
    pub fn toggle(&mut self, hunk: usize, line: usize) -> Result<bool, String> {
        let source = self
            .hunks
            .get(hunk)
            .ok_or_else(|| format!("hunk {hunk} is out of range"))?;
        validate_selection(source, &[line])?;
        let selection = self
            .selected
            .get_mut(hunk)
            .ok_or_else(|| format!("hunk {hunk} is out of range"))?;
        match selection.binary_search(&line) {
            Ok(position) => {
                selection.remove(position);
                Ok(false)
            }
            Err(position) => {
                selection.insert(position, line);
                Ok(true)
            }
        }
    }

    /// Select every changed line of one hunk.
    pub fn select_all(&mut self, hunk: usize) -> bool {
        let Some(source) = self.hunks.get(hunk) else {
            return false;
        };
        let lines = (0..source.lines.len())
            .filter(|&index| !source.lines[index].starts_with(' '))
            .collect();
        if let Some(selection) = self.selected.get_mut(hunk) {
            *selection = lines;
            true
        } else {
            false
        }
    }

    /// Drop every selection of one hunk.
    pub fn clear(&mut self, hunk: usize) -> bool {
        let Some(selection) = self.selected.get_mut(hunk) else {
            return false;
        };
        selection.clear();
        true
    }

    /// Drop every selection.
    pub fn clear_all(&mut self) {
        for selection in &mut self.selected {
            selection.clear();
        }
    }

    /// Total selected lines.
    pub fn selected_count(&self) -> usize {
        self.selected.iter().map(Vec::len).sum()
    }

    /// Hunks with at least one selected line.
    pub fn staged_hunks(&self) -> usize {
        self.selected
            .iter()
            .filter(|lines| !lines.is_empty())
            .count()
    }

    /// Whether nothing is selected, so there is no patch to stage.
    pub fn is_empty(&self) -> bool {
        self.selected_count() == 0
    }

    /// Check every hunk's selection against its lines.
    pub fn validate(&self) -> Result<(), String> {
        for (index, selection) in self.selected.iter().enumerate() {
            if let Some(hunk) = self.hunks.get(index) {
                validate_selection(hunk, selection)?;
            }
        }
        Ok(())
    }

    /// The patch for the current selection; empty when nothing is selected.
    pub fn patch(&self) -> String {
        let staged: Vec<Hunk> = self
            .hunks
            .iter()
            .zip(&self.selected)
            .filter(|(_, selection)| !selection.is_empty())
            .map(|(hunk, selection)| select_lines(hunk, selection))
            .collect();
        if staged.is_empty() {
            String::new()
        } else {
            to_patch(&self.file, &staged)
        }
    }

    /// One-line status for the commit view.
    pub fn summary(&self) -> String {
        format!(
            "{} line(s) in {} of {} hunk(s) selected",
            self.selected_count(),
            self.staged_hunks(),
            self.hunks.len()
        )
    }
}

/// Read `@@ -old_start,old_count +new_start,new_count @@`.
fn parse_header(header: &str) -> Option<(usize, usize, usize, usize)> {
    let rest = header.strip_prefix("@@ -")?;
    let (old_start, old_count, rest) = parse_range(rest)?;
    let rest = rest.strip_prefix(" +")?;
    let (new_start, new_count, _) = parse_range(rest)?;
    Some((old_start, old_count, new_start, new_count))
}

/// Read `start` or `start,count`; a missing count means one line, as in git.
fn parse_range(text: &str) -> Option<(usize, usize, &str)> {
    let (start, rest) = take_number(text)?;
    if let Some(after_comma) = rest.strip_prefix(',') {
        let (count, rest) = take_number(after_comma)?;
        Some((start, count, rest))
    } else {
        Some((start, 1, rest))
    }
}

fn take_number(text: &str) -> Option<(usize, &str)> {
    let len = text
        .bytes()
        .take_while(|byte| byte.is_ascii_digit())
        .count();
    if len == 0 {
        return None;
    }
    let value = text.get(..len)?.parse::<usize>().ok()?;
    Some((value, text.get(len..)?))
}

/// Count old and new lines from the markers, which is the only source we trust.
fn line_counts(lines: &[String]) -> (usize, usize) {
    let mut old_count = 0;
    let mut new_count = 0;
    for line in lines {
        match line.chars().next() {
            Some(' ') => {
                old_count += 1;
                new_count += 1;
            }
            Some('-') => old_count += 1,
            Some('+') => new_count += 1,
            _ => {}
        }
    }
    (old_count, new_count)
}

fn header_with_counts(header: &str, old_count: usize, new_count: usize) -> String {
    match parse_header(header) {
        Some((old_start, _, new_start, _)) => {
            format!(
                "@@ -{},{} +{},{} @@",
                old_start, old_count, new_start, new_count
            )
        }
        // A hand-built hunk may carry a header we cannot read; keeping it beats
        // inventing line numbers that would make the patch apply in the wrong
        // place.
        None => header.to_string(),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    const TWO_HUNKS: &str = r"diff --git a/src/demo.rs b/src/demo.rs
index 1111111..2222222 100644
--- a/src/demo.rs
+++ b/src/demo.rs
@@ -1,3 +1,4 @@
 fn main() {
-    old();
+    new();
+    extra();
     done();
@@ -10,2 +11,2 @@
 keep();
-remove();
+add();
";

    const ONE_HUNK: &str =
        "--- a/notes.txt\n+++ b/notes.txt\n@@ -1,3 +1,4 @@\n keep\n-old\n+new\n+extra\n tail\n";

    fn one_hunk() -> Hunk {
        parse(ONE_HUNK).remove(0)
    }

    #[test]
    fn parses_two_hunks() {
        let hunks = parse(TWO_HUNKS);
        assert_eq!(hunks.len(), 2);
        assert_eq!(hunks[0].lines.len(), 5);
        assert_eq!(hunks[1].lines.len(), 3);
    }

    #[test]
    fn keeps_headers_and_markers() {
        let hunks = parse(TWO_HUNKS);
        assert_eq!(hunks[0].header, "@@ -1,3 +1,4 @@");
        assert_eq!(hunks[1].header, "@@ -10,2 +11,2 @@");
        assert_eq!(hunks[0].lines[0], " fn main() {");
        assert_eq!(hunks[0].lines[1], "-    old();");
        assert_eq!(hunks[0].lines[2], "+    new();");
    }

    #[test]
    fn select_drops_unselected_additions() {
        let staged = select_lines(&one_hunk(), &[0, 1, 2, 4]);
        assert_eq!(
            staged.lines,
            vec![
                " keep".to_string(),
                "-old".to_string(),
                "+new".to_string(),
                " tail".to_string(),
            ]
        );
    }

    #[test]
    fn select_turns_unselected_removals_into_context() {
        let staged = select_lines(&one_hunk(), &[0, 2, 3, 4]);
        assert_eq!(
            staged.lines,
            vec![
                " keep".to_string(),
                " old".to_string(),
                "+new".to_string(),
                "+extra".to_string(),
                " tail".to_string(),
            ]
        );
    }

    #[test]
    fn header_is_recounted() {
        let staged = select_lines(&one_hunk(), &[0, 4]);
        // The dropped removal still counts on the old side as context.
        assert_eq!(staged.header, "@@ -1,3 +1,3 @@");
        assert_eq!(
            staged.lines,
            vec![" keep".to_string(), " old".to_string(), " tail".to_string(),]
        );
    }

    #[test]
    fn to_patch_formats_file_and_hunks() {
        let staged = select_lines(&one_hunk(), &[0, 1, 2, 4]);
        let patch = to_patch("notes.txt", &[staged]);
        assert_eq!(
            patch,
            "--- a/notes.txt\n+++ b/notes.txt\n@@ -1,3 +1,3 @@\n keep\n-old\n+new\n tail\n"
        );
    }

    #[test]
    fn preview_shows_header_then_marked_lines() {
        assert_eq!(
            preview(ONE_HUNK),
            vec![
                "@@ -1,3 +1,4 @@".to_string(),
                "    keep".to_string(),
                "  - old".to_string(),
                "  + new".to_string(),
                "  + extra".to_string(),
                "    tail".to_string(),
            ]
        );
    }

    #[test]
    fn counts_added_and_removed_lines() {
        assert_eq!(count_changes(&one_hunk()), (2, 1));
    }

    #[test]
    fn validate_accepts_changed_lines() {
        assert_eq!(validate_selection(&one_hunk(), &[1, 2, 3]), Ok(()));
    }

    #[test]
    fn validate_rejects_out_of_range() {
        assert!(validate_selection(&one_hunk(), &[5]).is_err());
    }

    #[test]
    fn validate_rejects_context_lines() {
        assert!(validate_selection(&one_hunk(), &[0]).is_err());
    }

    #[test]
    fn stages_through_git_apply() {
        assert_eq!(
            stage_command("changes.patch"),
            "git apply --cached \"changes.patch\""
        );
        assert_eq!(
            stage_args("changes.patch"),
            vec!["apply", "--cached", "changes.patch"]
        );
    }

    #[test]
    fn session_starts_with_nothing_selected() {
        let session = Session::new("src/demo.rs", TWO_HUNKS);
        assert_eq!(session.hunks().len(), 2);
        assert!(session.is_empty());
        assert_eq!(session.patch(), "");
        assert_eq!(session.summary(), "0 line(s) in 0 of 2 hunk(s) selected");
        assert_eq!(session.validate(), Ok(()));
    }

    #[test]
    fn session_toggles_only_changed_lines() {
        let mut session = Session::new("notes.txt", ONE_HUNK);
        assert_eq!(session.toggle(0, 1), Ok(true));
        assert!(session.is_selected(0, 1));
        assert_eq!(session.toggle(0, 1), Ok(false));
        assert!(!session.is_selected(0, 1));

        assert!(session.toggle(0, 0).is_err(), "context line");
        assert!(session.toggle(0, 9).is_err(), "out of range line");
        assert!(session.toggle(9, 0).is_err(), "out of range hunk");
    }

    #[test]
    fn session_select_all_takes_changed_lines() {
        let mut session = Session::new("notes.txt", ONE_HUNK);
        assert!(session.select_all(0));
        assert_eq!(session.selected(0), &[1, 2, 3]);
        assert_eq!(session.selected_count(), 3);
        assert!(!session.select_all(9));
    }

    #[test]
    fn session_patch_contains_only_staged_hunks() {
        let mut session = Session::new("src/demo.rs", TWO_HUNKS);
        session.toggle(1, 1).expect("removal");
        session.toggle(1, 2).expect("addition");
        let patch = session.patch();
        assert!(patch.starts_with("--- a/src/demo.rs\n+++ b/src/demo.rs\n"));
        assert!(patch.contains("@@ -10,2 +11,2 @@"), "{patch}");
        assert!(
            !patch.contains("fn main()"),
            "unstaged hunk leaked: {patch}"
        );
    }

    #[test]
    fn session_patch_matches_select_lines() {
        let mut session = Session::new("notes.txt", ONE_HUNK);
        session.toggle(0, 2).expect("addition");
        let hunk = parse(ONE_HUNK).remove(0);
        assert_eq!(
            session.patch(),
            to_patch("notes.txt", &[select_lines(&hunk, &[2])])
        );
    }

    #[test]
    fn session_clears_selections() {
        let mut session = Session::new("src/demo.rs", TWO_HUNKS);
        assert!(session.select_all(0));
        assert!(session.select_all(1));
        assert!(session.clear(1));
        assert_eq!(session.staged_hunks(), 1);
        session.clear_all();
        assert!(session.is_empty());
        assert!(!session.clear(9));
    }

    #[test]
    fn session_validate_rejects_a_bad_selection() {
        let hunk = parse(ONE_HUNK).remove(0);
        let session = Session {
            file: "notes.txt".to_string(),
            hunks: vec![hunk],
            selected: vec![vec![0]],
        };
        assert!(session.validate().is_err());
    }
}
