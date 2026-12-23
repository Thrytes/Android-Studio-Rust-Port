//! Reverting a working-tree hunk.
//!
//! The commit view lets the user undo a whole hunk or only the lines they
//! picked. Reverting is a reverse apply: the file on disk is the *new* side of
//! the hunk, so `+` lines must be present and are removed, `-` lines are absent
//! and come back, and context lines must still match or the hunk no longer
//! applies.
//!
//! Indices into [`Hunk::lines`] are 0-based, while file positions are 1-based
//! as in unified diffs.

/// One unified-diff hunk: where it starts in the old file and its body lines.
///
/// Body lines keep their marker (` `, `+`, `-`) so the same hunk can be
/// displayed, validated and re-applied without a second representation.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Hunk {
    /// 1-based start on the old side.
    pub old_start: usize,
    /// 1-based start on the new side: the position in the file on disk when
    /// reverting.
    pub new_start: usize,
    pub lines: Vec<String>,
}

/// Collect every unified-diff hunk in `patch`.
///
/// File headers and anything before the first `@@` header are ignored. Body
/// lines are bounded by the counts in the header, so a following `---`/`+++`
/// file header is never mistaken for hunk content.
pub fn parse(patch: &str) -> Vec<Hunk> {
    let mut hunks = Vec::new();
    // Hunk under construction plus how many old/new lines it still expects.
    let mut current: Option<(Hunk, usize, usize)> = None;

    for raw in patch.lines() {
        // Patches produced on Windows may keep CRLF endings.
        let line = raw.strip_suffix('\r').unwrap_or(raw);

        if line.starts_with("@@") {
            if let Some((hunk, _, _)) = current.take() {
                hunks.push(hunk);
            }
            if let Some((old_start, old_count, new_start, new_count)) = parse_header(line) {
                current = Some((
                    Hunk {
                        old_start,
                        new_start,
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

/// Reverse-apply the whole hunk, returning the restored old text.
///
/// `None` means the file no longer matches the hunk: a context line or an
/// added line is missing or different, so guessing where to undo would corrupt
/// the file.
pub fn revert_hunk(text: &str, hunk: &Hunk) -> Option<String> {
    apply(text, hunk, |_| true)
}

/// Reverse-apply only the selected 0-based hunk line indices.
///
/// Selected `+` lines are removed and selected `-` lines are inserted;
/// unselected changes stay applied exactly as they are on disk. Context lines
/// are always matched, never changed.
pub fn revert_lines(text: &str, hunk: &Hunk, selected: &[usize]) -> Option<String> {
    // An index that does not map to a hunk line would silently revert the
    // wrong thing, so refuse the whole request instead.
    if selected.iter().any(|&index| index >= hunk.lines.len()) {
        return None;
    }
    apply(text, hunk, |index| selected.contains(&index))
}

/// Check that every selected index exists and is not a context line.
///
/// Context lines exist in both versions; reverting one is meaningless and
/// usually means the UI passed the wrong index.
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
            return Err(format!("line {} is context and cannot be reverted", index));
        }
    }
    Ok(())
}

/// Human-readable count: `2 hunk(s), 1 reverted`.
pub fn summary(hunks: &[Hunk], reverted: usize) -> String {
    format!("{} hunk(s), {} reverted", hunks.len(), reverted)
}

/// Revert the selected lines across several hunks of one file.
///
/// `selected[i]` are the 0-based line indices of `hunks[i]` to revert. Hunks
/// are applied from the last to the first: reverting an earlier hunk changes
/// the line count and would shift every later hunk's position. `None` when a
/// selection is invalid or any hunk no longer matches the text - the file is
/// then left untouched by the caller.
pub fn revert_selected(text: &str, hunks: &[Hunk], selected: &[Vec<usize>]) -> Option<String> {
    if hunks.len() != selected.len() {
        return None;
    }
    for (hunk, indices) in hunks.iter().zip(selected) {
        validate_selection(hunk, indices).ok()?;
    }
    let mut text = text.to_string();
    for (hunk, indices) in hunks.iter().zip(selected).rev() {
        if indices.is_empty() {
            continue;
        }
        text = revert_lines(&text, hunk, indices)?;
    }
    Some(text)
}

/// One file's revert selection across its hunks.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Session {
    path: String,
    hunks: Vec<Hunk>,
    selections: Vec<Vec<usize>>,
    original: String,
}

impl Session {
    /// Start a selection for `patch` against the file's current `text`.
    pub fn new(path: &str, patch: &str, text: &str) -> Session {
        let hunks = parse(patch);
        let selections = vec![Vec::new(); hunks.len()];
        Session {
            path: path.to_string(),
            hunks,
            selections,
            original: text.to_string(),
        }
    }

    pub fn path(&self) -> &str {
        &self.path
    }

    pub fn hunks(&self) -> &[Hunk] {
        &self.hunks
    }

    pub fn selected(&self, hunk: usize) -> &[usize] {
        self.selections.get(hunk).map(Vec::as_slice).unwrap_or(&[])
    }

    pub fn is_selected(&self, hunk: usize, line: usize) -> bool {
        self.selected(hunk).contains(&line)
    }

    /// Select or deselect one hunk line; context lines are rejected.
    pub fn toggle(&mut self, hunk: usize, line: usize) -> Result<bool, String> {
        let target = self
            .hunks
            .get(hunk)
            .ok_or_else(|| format!("hunk {hunk} is out of range"))?;
        validate_selection(target, &[line])?;
        let selection = self
            .selections
            .get_mut(hunk)
            .ok_or_else(|| format!("hunk {hunk} is out of range"))?;
        if let Some(position) = selection.iter().position(|&index| index == line) {
            selection.remove(position);
            Ok(false)
        } else {
            selection.push(line);
            selection.sort_unstable();
            Ok(true)
        }
    }

    /// Select every changed line of one hunk.
    pub fn select_all(&mut self, hunk: usize) -> bool {
        let Some(target) = self.hunks.get(hunk) else {
            return false;
        };
        let indices: Vec<usize> = target
            .lines
            .iter()
            .enumerate()
            .filter(|(_, line)| !line.starts_with(' '))
            .map(|(index, _)| index)
            .collect();
        if indices.is_empty() {
            return false;
        }
        if let Some(selection) = self.selections.get_mut(hunk) {
            *selection = indices;
        }
        true
    }

    /// Clear one hunk's selection.
    pub fn clear(&mut self, hunk: usize) -> bool {
        match self.selections.get_mut(hunk) {
            Some(selection) if !selection.is_empty() => {
                selection.clear();
                true
            }
            _ => false,
        }
    }

    pub fn selected_count(&self) -> usize {
        self.selections.iter().map(Vec::len).sum()
    }

    /// The file text after reverting the selection, or None when it does not
    /// apply (the caller then shows the error instead of writing).
    pub fn preview(&self) -> Option<String> {
        revert_selected(&self.original, &self.hunks, &self.selections)
    }

    pub fn summary(&self) -> String {
        format!(
            "{} - {} selected",
            summary(
                &self.hunks,
                self.selections.iter().filter(|s| !s.is_empty()).count()
            ),
            self.selected_count()
        )
    }
}

/// Reverse-apply `hunk` to `text`, keeping only changes accepted by `selected`.
fn apply<F>(text: &str, hunk: &Hunk, selected: F) -> Option<String>
where
    F: Fn(usize) -> bool,
{
    let (lines, ending, trailing_newline) = split_text(text);
    let start = hunk_start(hunk);
    if start > lines.len() {
        return None;
    }

    let mut out: Vec<String> = Vec::with_capacity(lines.len() + hunk.lines.len());
    out.extend(lines[..start].iter().cloned());

    let mut cursor = start;
    for (index, hunk_line) in hunk.lines.iter().enumerate() {
        let marker = hunk_line.chars().next()?;
        let body = hunk_line.get(1..).unwrap_or("");
        match marker {
            // Context is in both versions: it must still match and always stays.
            ' ' => {
                let line = lines.get(cursor)?;
                if line.as_str() != body {
                    return None;
                }
                out.push(line.clone());
                cursor += 1;
            }
            // The addition is on disk now; drop it when selected, else keep it.
            '+' => {
                let line = lines.get(cursor)?;
                if line.as_str() != body {
                    return None;
                }
                if !selected(index) {
                    out.push(line.clone());
                }
                cursor += 1;
            }
            // The removal is not on disk; put it back only when selected.
            '-' => {
                if selected(index) {
                    out.push(body.to_string());
                }
            }
            _ => return None,
        }
    }
    out.extend(lines[cursor..].iter().cloned());

    Some(join_text(&out, ending, trailing_newline))
}

/// 0-based index in the file where the hunk begins.
///
/// Reverting applies the hunk to the *new* side (the file on disk), so the
/// position comes from `new_start`, not `old_start`: earlier hunks in the
/// same patch may have changed the line count. `new_start` is 1-based. A hunk
/// with no new-side lines is a pure deletion, and git points it at the line
/// after which to delete, so only that case keeps the start as-is instead of
/// subtracting one.
fn hunk_start(hunk: &Hunk) -> usize {
    let new_count = hunk
        .lines
        .iter()
        .filter(|line| !line.starts_with('-'))
        .count();
    if new_count == 0 {
        hunk.new_start
    } else {
        hunk.new_start.saturating_sub(1)
    }
}

/// Split `text` into lines plus what is needed to rebuild it unchanged.
fn split_text(text: &str) -> (Vec<String>, &'static str, bool) {
    // Rebuild with the same ending style so a revert does not rewrite CRLF
    // files as LF just because the patch was read on Windows.
    let ending = if text.contains("\r\n") { "\r\n" } else { "\n" };
    let trailing_newline = text.ends_with('\n');
    let lines = text.lines().map(str::to_string).collect();
    (lines, ending, trailing_newline)
}

fn join_text(lines: &[String], ending: &str, trailing_newline: bool) -> String {
    let mut out = lines.join(ending);
    if trailing_newline && !lines.is_empty() {
        out.push_str(ending);
    }
    out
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

    const MIXED: &str = "--- a/src/main.rs\n+++ b/src/main.rs\n@@ -1,3 +1,4 @@\n fn main() {\n-    old();\n+    new();\n+    extra();\n     done();\n";
    const MIXED_NEW: &str = "fn main() {\n    new();\n    extra();\n    done();\n";

    fn mixed_hunk() -> Hunk {
        parse(MIXED).remove(0)
    }

    #[test]
    fn parses_two_hunks_with_starts() {
        let hunks = parse(TWO_HUNKS);
        assert_eq!(hunks.len(), 2);
        assert_eq!(hunks[0].old_start, 1);
        assert_eq!(hunks[0].new_start, 1);
        assert_eq!(hunks[1].old_start, 10);
        assert_eq!(hunks[1].new_start, 11);
        assert_eq!(hunks[0].lines.len(), 5);
        assert_eq!(hunks[1].lines.len(), 3);
    }

    #[test]
    fn revert_hunk_removes_added_lines() {
        let hunk = parse("@@ -1,1 +1,2 @@\n keep\n+extra\n").remove(0);
        assert_eq!(
            revert_hunk("keep\nextra\n", &hunk).as_deref(),
            Some("keep\n")
        );
    }

    #[test]
    fn revert_hunk_reinserts_removed_lines() {
        let hunk = parse("@@ -1,2 +1,1 @@\n keep\n-gone\n").remove(0);
        assert_eq!(
            revert_hunk("keep\n", &hunk).as_deref(),
            Some("keep\ngone\n")
        );
    }

    #[test]
    fn revert_hunk_restores_mixed_hunk() {
        assert_eq!(
            revert_hunk(MIXED_NEW, &mixed_hunk()).as_deref(),
            Some("fn main() {\n    old();\n    done();\n")
        );
    }

    #[test]
    fn revert_hunk_context_mismatch_is_none() {
        let changed = "fn renamed() {\n    new();\n    extra();\n    done();\n";
        assert_eq!(revert_hunk(changed, &mixed_hunk()), None);
    }

    #[test]
    fn revert_selected_only_one_line() {
        let reverted = revert_lines(MIXED_NEW, &mixed_hunk(), &[2]).unwrap();
        assert_eq!(reverted, "fn main() {\n    extra();\n    done();\n");
    }

    #[test]
    fn unselected_addition_stays_applied() {
        let reverted = revert_lines(MIXED_NEW, &mixed_hunk(), &[1]).unwrap();
        assert_eq!(
            reverted,
            "fn main() {\n    old();\n    new();\n    extra();\n    done();\n"
        );
    }

    #[test]
    fn validate_accepts_changed_lines() {
        assert_eq!(validate_selection(&mixed_hunk(), &[1, 2, 3]), Ok(()));
    }

    #[test]
    fn validate_out_of_range_is_err() {
        assert!(validate_selection(&mixed_hunk(), &[5]).is_err());
    }

    #[test]
    fn validate_context_is_err() {
        assert!(validate_selection(&mixed_hunk(), &[0]).is_err());
    }

    #[test]
    fn summary_counts_hunks_and_reverted() {
        assert_eq!(summary(&parse(TWO_HUNKS), 1), "2 hunk(s), 1 reverted");
    }

    #[test]
    fn empty_patch_has_no_hunks() {
        assert!(parse("").is_empty());
    }

    #[test]
    fn keeps_windows_line_endings() {
        let hunk = parse("@@ -1,1 +1,2 @@\n keep\n+extra\n").remove(0);
        assert_eq!(
            revert_hunk("keep\r\nextra\r\n", &hunk).as_deref(),
            Some("keep\r\n")
        );
    }

    #[test]
    fn keeps_missing_trailing_newline() {
        let hunk = parse("@@ -1,1 +1,2 @@\n keep\n+extra\n").remove(0);
        assert_eq!(revert_hunk("keep\nextra", &hunk).as_deref(), Some("keep"));
    }

    /// Two hunks where the first adds a line, so the second's old and new
    /// starts differ: reverting must use the new-side position.
    const SHIFTED: &str = "@@ -1,1 +1,2 @@\n keep\n+first\n@@ -3,1 +4,2 @@\n five\n+second\n";
    const SHIFTED_NEW: &str = "keep\nfirst\nfour\nfive\nsecond\n";

    #[test]
    fn hunk_start_uses_the_new_side() {
        let hunks = parse(SHIFTED);
        // new_start 4 -> index 3 is "five"; old_start would point at "four".
        assert_eq!(
            revert_hunk(SHIFTED_NEW, &hunks[1]).as_deref(),
            Some("keep\nfirst\nfour\nfive\n")
        );
    }

    #[test]
    fn revert_selected_applies_hunks_from_the_last_to_the_first() {
        let hunks = parse(SHIFTED);
        let reverted = revert_selected(SHIFTED_NEW, &hunks, &[vec![1], vec![1]]).unwrap();
        assert_eq!(reverted, "keep\nfour\nfive\n");
    }

    #[test]
    fn revert_selected_rejects_bad_selections() {
        let hunks = parse(SHIFTED);
        // One selection list per hunk is required.
        assert_eq!(revert_selected(SHIFTED_NEW, &hunks, &[vec![1]]), None);
        // Index 0 is a context line.
        assert_eq!(
            revert_selected(SHIFTED_NEW, &hunks, &[vec![0], vec![]]),
            None
        );
        // An out-of-range line.
        assert_eq!(
            revert_selected(SHIFTED_NEW, &hunks, &[vec![9], vec![]]),
            None
        );
    }

    #[test]
    fn session_toggles_and_rejects_context() {
        let mut session = Session::new("src/main.rs", MIXED, MIXED_NEW);
        assert_eq!(session.path(), "src/main.rs");
        assert_eq!(session.hunks().len(), 1);
        assert!(session.toggle(0, 1).unwrap());
        assert!(session.is_selected(0, 1));
        assert!(!session.toggle(0, 1).unwrap());
        assert!(session.toggle(0, 0).is_err());
        assert!(session.toggle(9, 0).is_err());
    }

    #[test]
    fn session_select_all_and_clear() {
        let mut session = Session::new("src/main.rs", MIXED, MIXED_NEW);
        assert!(session.select_all(0));
        assert_eq!(session.selected(0), &[1, 2, 3]);
        assert_eq!(session.selected_count(), 3);
        assert!(session.clear(0));
        assert!(!session.clear(0));
        assert_eq!(session.selected_count(), 0);
        assert!(!session.select_all(9));
    }

    #[test]
    fn session_preview_reverts_the_selection() {
        let mut session = Session::new("src/main.rs", MIXED, MIXED_NEW);
        session.toggle(0, 3).unwrap();
        assert_eq!(
            session.preview().as_deref(),
            Some("fn main() {\n    new();\n    done();\n")
        );
    }

    #[test]
    fn session_summary_counts_hunks_and_lines() {
        let mut session = Session::new("src/main.rs", SHIFTED, SHIFTED_NEW);
        session.toggle(0, 1).unwrap();
        session.toggle(1, 1).unwrap();
        assert_eq!(session.summary(), "2 hunk(s), 2 reverted - 2 selected");
    }
}
