//! Three-way merge editor: reconcile base, left and right edits line by line.
//!
//! Lines that survive unchanged in all three inputs anchor the walk; whatever
//! sits between two anchors is one region, decided as a whole:
//!
//! - changed in only one side: that side wins,
//! - changed identically on both sides: the change is kept once,
//! - changed differently: a [`Conflict`] is recorded and git-style markers are
//!   written into the output for the user to resolve.
//!
//! Matching is an LCS over lines with the common prefix and suffix trimmed
//! first, so the quadratic table only covers the edited span. Line splitting
//! follows `str::lines` (CRLF is normalized, terminators are dropped); the
//! final-newline bit is merged separately because it is not a line.

/// One unresolved region of the merge.
///
/// `start` is the 0-based line index in the merged output where the conflict
/// begins, i.e. where the `<<<<<<< left` marker was written. `base`, `left`
/// and `right` hold the lines each input had for the region.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Conflict {
    pub start: usize,
    pub base: Vec<String>,
    pub left: Vec<String>,
    pub right: Vec<String>,
}

/// Merge `left` and `right` edits of `base` line by line.
///
/// Returns the merged text and every conflict left unresolved, in output
/// order. Conflicting regions are written with [`markers`], so the result is a
/// marked file that [`parse_markers`] can read back.
pub fn merge(base: &str, left: &str, right: &str) -> (String, Vec<Conflict>) {
    let base_lines = lines(base);
    let left_lines = lines(left);
    let right_lines = lines(right);

    let left_match = matches(&base_lines, &left_lines);
    let right_match = matches(&base_lines, &right_lines);

    // An anchor is a base line both sides kept; regions between anchors are
    // reconciled independently, which is what keeps distant edits from
    // colliding.
    let anchors = (0..base_lines.len())
        .filter_map(|i| Some((i, left_match[i]?, right_match[i]?)))
        .chain(std::iter::once((
            base_lines.len(),
            left_lines.len(),
            right_lines.len(),
        )));

    let mut out = Vec::new();
    let mut conflicts = Vec::new();
    let (mut base_from, mut left_from, mut right_from) = (0, 0, 0);
    for (base_to, left_to, right_to) in anchors {
        reconcile(
            &base_lines[base_from..base_to],
            &left_lines[left_from..left_to],
            &right_lines[right_from..right_to],
            &mut out,
            &mut conflicts,
        );
        if base_to == base_lines.len() {
            // End sentinel: the trailing region is already reconciled.
            continue;
        }
        // The anchor line is identical in all three inputs: copy it once.
        out.push(base_lines[base_to].clone());
        base_from = base_to + 1;
        left_from = left_to + 1;
        right_from = right_to + 1;
    }

    let trailing = final_newline(base, left, right);
    (join(&out, trailing), conflicts)
}

/// Rewrite one conflict as the chosen lines.
///
/// `choice` is `"left"`, `"right"` or `"base"`; any other text is inserted
/// verbatim, which lets an editor drop in a hand-written resolution.
pub fn resolve(conflict: &Conflict, choice: &str) -> String {
    let lines = match choice {
        "left" => &conflict.left,
        "right" => &conflict.right,
        "base" => &conflict.base,
        _ => return choice.to_string(),
    };
    lines.join("\n")
}

/// Compare a merged file with the expected result.
///
/// Returns `- line` for lines the merge kept that should not be there and
/// `+ line` for expected lines the merge is missing, in file order. Empty when
/// the two agree.
pub fn verify(merged: &str, expected: &str) -> Vec<String> {
    let merged_lines = lines(merged);
    let expected_lines = lines(expected);
    let matched = matches(&merged_lines, &expected_lines);

    let mut out = Vec::new();
    let mut expected_from = 0;
    for (index, matched_to) in matched.iter().enumerate() {
        match matched_to {
            Some(expected_index) => {
                // Expected lines skipped since the last match are missing.
                for line in &expected_lines[expected_from..*expected_index] {
                    out.push(format!("+ {line}"));
                }
                expected_from = *expected_index + 1;
            }
            None => out.push(format!("- {}", merged_lines[index])),
        }
    }
    for line in &expected_lines[expected_from..] {
        out.push(format!("+ {line}"));
    }
    out
}

/// Render a conflict as a git-style marked block.
///
/// The block is `<<<<<<< left`, the left lines, `=======`, the right lines and
/// `>>>>>>> right`, with no trailing newline of its own.
pub fn markers(conflict: &Conflict) -> String {
    let mut out = String::from("<<<<<<< left");
    for line in &conflict.left {
        out.push('\n');
        out.push_str(line);
    }
    out.push_str("\n=======");
    for line in &conflict.right {
        out.push('\n');
        out.push_str(line);
    }
    out.push_str("\n>>>>>>> right");
    out
}

/// Read conflicts back out of a marked file.
///
/// Marker lines may carry a label after the arrows (git writes
/// `<<<<<<< HEAD`). A block without a `=======` separator is read as all-left.
/// `base` is empty because markers do not carry the original base text.
pub fn parse_markers(text: &str) -> Vec<Conflict> {
    let lines: Vec<&str> = text.lines().collect();
    let mut conflicts = Vec::new();
    let mut index = 0;
    while index < lines.len() {
        if !is_left_marker(lines[index]) {
            index += 1;
            continue;
        }
        let start = index;
        let mut left = Vec::new();
        let mut right = Vec::new();
        index += 1;
        while index < lines.len()
            && !is_separator(lines[index])
            && !is_right_marker(lines[index])
            && !is_left_marker(lines[index])
        {
            left.push(lines[index].to_string());
            index += 1;
        }
        if index < lines.len() && is_separator(lines[index]) {
            index += 1;
            while index < lines.len()
                && !is_right_marker(lines[index])
                && !is_left_marker(lines[index])
            {
                right.push(lines[index].to_string());
                index += 1;
            }
        }
        if index < lines.len() && is_right_marker(lines[index]) {
            index += 1;
        }
        conflicts.push(Conflict {
            start,
            base: Vec::new(),
            left,
            right,
        });
    }
    conflicts
}

/// Which input pane of the merge editor.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Pane {
    Base,
    Left,
    Right,
}

impl Pane {
    /// Title shown on the pane.
    pub fn label(self) -> &'static str {
        match self {
            Pane::Base => "Base",
            Pane::Left => "Left (mine)",
            Pane::Right => "Right (theirs)",
        }
    }
}

/// One conflict plus its resolution state.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Hunk {
    pub conflict: Conflict,
    /// Chosen output lines; `None` while the conflict is unresolved.
    pub resolution: Option<Vec<String>>,
}

/// Interactive three-way merge session behind the merge editor (RS-302).
///
/// The session keeps the three inputs, the marked merge output and one
/// [`Hunk`] per conflict. Resolving a hunk replaces its marker block in
/// [`Session::merged`]; the merged text is rebuilt from the original marked
/// output, so resolutions never shift the positions of later hunks.
#[derive(Debug, Clone)]
pub struct Session {
    base: String,
    left: String,
    right: String,
    /// Merge output with every conflict still marked.
    marked: String,
    /// Conflicts in output order, parallel to the marker blocks.
    hunks: Vec<Hunk>,
    /// Selected hunk in the editor.
    active: usize,
}

impl Session {
    /// Merge the three inputs and start with every conflict unresolved.
    pub fn new(base: &str, left: &str, right: &str) -> Session {
        let (marked, conflicts) = merge(base, left, right);
        let hunks = conflicts
            .into_iter()
            .map(|conflict| Hunk {
                conflict,
                resolution: None,
            })
            .collect();
        Session {
            base: base.to_string(),
            left: left.to_string(),
            right: right.to_string(),
            marked,
            hunks,
            active: 0,
        }
    }

    /// Text of one input pane.
    pub fn pane(&self, pane: Pane) -> &str {
        match pane {
            Pane::Base => &self.base,
            Pane::Left => &self.left,
            Pane::Right => &self.right,
        }
    }

    /// Merge output with conflict markers still in place.
    pub fn marked(&self) -> &str {
        &self.marked
    }

    /// Every hunk in output order.
    pub fn hunks(&self) -> &[Hunk] {
        &self.hunks
    }

    /// One hunk by index.
    pub fn hunk(&self, index: usize) -> Option<&Hunk> {
        self.hunks.get(index)
    }

    /// Index of the selected hunk, when there is any conflict at all.
    pub fn active(&self) -> Option<usize> {
        (!self.hunks.is_empty()).then_some(self.active)
    }

    /// The selected hunk.
    pub fn active_hunk(&self) -> Option<&Hunk> {
        self.hunks.get(self.active)
    }

    /// Select a hunk; out-of-range indices are ignored.
    pub fn select(&mut self, index: usize) -> bool {
        if index < self.hunks.len() {
            self.active = index;
            true
        } else {
            false
        }
    }

    /// Select the next unresolved hunk, wrapping around; `None` when all are
    /// resolved.
    pub fn next_pending(&mut self) -> Option<usize> {
        self.step_pending(true)
    }

    /// Select the previous unresolved hunk, wrapping around.
    pub fn prev_pending(&mut self) -> Option<usize> {
        self.step_pending(false)
    }

    fn step_pending(&mut self, forward: bool) -> Option<usize> {
        let len = self.hunks.len();
        for offset in 1..=len {
            let index = if forward {
                (self.active + offset) % len
            } else {
                (self.active + len - offset) % len
            };
            if self.hunks[index].resolution.is_none() {
                self.active = index;
                return Some(index);
            }
        }
        None
    }

    /// Resolve one hunk with `"left"`, `"right"`, `"base"` or literal text.
    pub fn resolve(&mut self, index: usize, choice: &str) -> bool {
        let Some(hunk) = self.hunks.get_mut(index) else {
            return false;
        };
        hunk.resolution = Some(resolution_lines(&hunk.conflict, choice));
        true
    }

    /// Resolve the selected hunk.
    pub fn resolve_active(&mut self, choice: &str) -> bool {
        self.resolve(self.active, choice)
    }

    /// Resolve every unresolved hunk the same way.
    pub fn resolve_all(&mut self, choice: &str) {
        for index in 0..self.hunks.len() {
            if self.hunks[index].resolution.is_none() {
                self.resolve(index, choice);
            }
        }
    }

    /// Return one hunk to the unresolved marker block.
    pub fn reset(&mut self, index: usize) -> bool {
        let Some(hunk) = self.hunks.get_mut(index) else {
            return false;
        };
        hunk.resolution = None;
        true
    }

    /// Return every hunk to the unresolved state.
    pub fn reset_all(&mut self) {
        for hunk in &mut self.hunks {
            hunk.resolution = None;
        }
    }

    /// Number of hunks with a chosen resolution.
    pub fn resolved(&self) -> usize {
        self.hunks
            .iter()
            .filter(|hunk| hunk.resolution.is_some())
            .count()
    }

    /// Number of hunks still showing markers.
    pub fn unresolved(&self) -> usize {
        self.hunks.len() - self.resolved()
    }

    /// Total conflict count.
    pub fn total(&self) -> usize {
        self.hunks.len()
    }

    /// Every conflict has a resolution.
    pub fn all_resolved(&self) -> bool {
        self.unresolved() == 0
    }

    /// One-line status for the editor header.
    pub fn summary(&self) -> String {
        format!("{}/{} conflicts resolved", self.resolved(), self.total())
    }

    /// The merged file with resolutions applied.
    pub fn merged(&self) -> String {
        let lines: Vec<&str> = self.marked.lines().collect();
        let mut out: Vec<String> = Vec::new();
        let mut cursor = 0;
        for hunk in &self.hunks {
            let conflict = &hunk.conflict;
            // `merge` wrote exactly `markers(&conflict).lines()` here.
            let span = conflict.left.len() + conflict.right.len() + 3;
            out.extend(lines[cursor..conflict.start].iter().map(|line| line.to_string()));
            match &hunk.resolution {
                Some(resolution) => out.extend(resolution.iter().cloned()),
                None => out.extend(
                    lines[conflict.start..conflict.start + span]
                        .iter()
                        .map(|line| line.to_string()),
                ),
            }
            cursor = conflict.start + span;
        }
        out.extend(lines[cursor..].iter().map(|line| line.to_string()));
        join(&out, self.marked.ends_with('\n'))
    }

    /// Compare the merged file with the expected result; empty when equal.
    pub fn verify(&self, expected: &str) -> Vec<String> {
        verify(&self.merged(), expected)
    }

    /// True when the merged file still contains conflict markers.
    pub fn has_markers(&self) -> bool {
        self.merged()
            .lines()
            .any(|line| is_left_marker(line) || is_separator(line) || is_right_marker(line))
    }
}

/// Lines a choice contributes to the output.
fn resolution_lines(conflict: &Conflict, choice: &str) -> Vec<String> {
    resolve(conflict, choice)
        .lines()
        .map(|line| line.to_string())
        .collect()
}

/// Decide one region between two anchors and append it to the output.
fn reconcile(
    base: &[String],
    left: &[String],
    right: &[String],
    out: &mut Vec<String>,
    conflicts: &mut Vec<Conflict>,
) {
    // One side untouched: take the other side wholesale.
    if left == base {
        out.extend(right.iter().cloned());
        return;
    }
    if right == base {
        out.extend(left.iter().cloned());
        return;
    }
    // Both sides made the same edit: keep it once.
    if left == right {
        out.extend(left.iter().cloned());
        return;
    }
    let conflict = Conflict {
        start: out.len(),
        base: base.to_vec(),
        left: left.to_vec(),
        right: right.to_vec(),
    };
    out.extend(markers(&conflict).lines().map(str::to_string));
    conflicts.push(conflict);
}

/// Split into lines without terminators, normalizing CRLF like `str::lines`.
fn lines(text: &str) -> Vec<String> {
    text.lines().map(str::to_string).collect()
}

/// Join lines back, appending a final newline only when asked.
fn join(lines: &[String], trailing_newline: bool) -> String {
    let mut text = lines.join("\n");
    if trailing_newline && !lines.is_empty() {
        text.push('\n');
    }
    text
}

/// Three-way merge of the final-newline bit.
///
/// The final newline is not a line, so the line merge never sees it. When the
/// sides agree, that wins; otherwise whichever side differs from base is the
/// one that edited it.
fn final_newline(base: &str, left: &str, right: &str) -> bool {
    let base = base.ends_with('\n');
    let left = left.ends_with('\n');
    let right = right.ends_with('\n');
    if left == right {
        left
    } else if left == base {
        right
    } else {
        left
    }
}

/// For each base line, the side line the LCS pairs it with, if any.
///
/// The common prefix and suffix are matched first; only the middle goes
/// through the quadratic LCS table, so unchanged surroundings cost nothing.
fn matches(base: &[String], side: &[String]) -> Vec<Option<usize>> {
    let mut matched = vec![None; base.len()];

    let mut start = 0;
    while start < base.len() && start < side.len() && base[start] == side[start] {
        matched[start] = Some(start);
        start += 1;
    }

    let mut end = 0;
    while end < base.len() - start
        && end < side.len() - start
        && base[base.len() - 1 - end] == side[side.len() - 1 - end]
    {
        matched[base.len() - 1 - end] = Some(side.len() - 1 - end);
        end += 1;
    }

    match_middle(
        &base[start..base.len() - end],
        &side[start..side.len() - end],
        start,
        &mut matched,
    );
    matched
}

/// LCS-match the trimmed middle, writing indices shifted by `offset`.
fn match_middle(base: &[String], side: &[String], offset: usize, matched: &mut [Option<usize>]) {
    if base.is_empty() || side.is_empty() {
        return;
    }
    let table = lcs_table(base, side);
    let (mut i, mut j) = (0, 0);
    while i < base.len() && j < side.len() {
        if base[i] == side[j] {
            matched[offset + i] = Some(offset + j);
            i += 1;
            j += 1;
        } else if table[i + 1][j] >= table[i][j + 1] {
            // Tie drops the base line, so a replacement reads delete first.
            i += 1;
        } else {
            j += 1;
        }
    }
}

/// Suffix LCS table: `table[i][j]` is the LCS length of `a[i..]` and `b[j..]`.
fn lcs_table(a: &[String], b: &[String]) -> Vec<Vec<usize>> {
    let mut table = vec![vec![0; b.len() + 1]; a.len() + 1];
    for i in (0..a.len()).rev() {
        for j in (0..b.len()).rev() {
            table[i][j] = if a[i] == b[j] {
                table[i + 1][j + 1] + 1
            } else {
                table[i + 1][j].max(table[i][j + 1])
            };
        }
    }
    table
}

/// Git writes a label after the arrows, so only the prefix is fixed.
fn is_left_marker(line: &str) -> bool {
    line.starts_with("<<<<<<<")
}

fn is_separator(line: &str) -> bool {
    line == "======="
}

fn is_right_marker(line: &str) -> bool {
    line.starts_with(">>>>>>>")
}

#[cfg(test)]
mod tests {
    use super::*;

    fn conflict_of(base: &[&str], left: &[&str], right: &[&str]) -> Conflict {
        Conflict {
            start: 0,
            base: base.iter().map(|line| line.to_string()).collect(),
            left: left.iter().map(|line| line.to_string()).collect(),
            right: right.iter().map(|line| line.to_string()).collect(),
        }
    }

    #[test]
    fn clean_merge_has_no_conflicts() {
        let (merged, conflicts) = merge(
            "one\ntwo\nthree\n",
            "one\ntwo\nthree\n",
            "one\ntwo\nthree\n",
        );
        assert_eq!(merged, "one\ntwo\nthree\n");
        assert!(conflicts.is_empty());
        // No final newline in, no final newline out.
        assert_eq!(merge("a\nb", "a\nb", "a\nb").0, "a\nb");
    }

    #[test]
    fn left_only_change_wins() {
        let (merged, conflicts) = merge("a\nb\nc\n", "a\nLEFT\nc\n", "a\nb\nc\n");
        assert_eq!(merged, "a\nLEFT\nc\n");
        assert!(conflicts.is_empty());
    }

    #[test]
    fn right_only_change_wins() {
        let (merged, conflicts) = merge("a\nb\nc\n", "a\nb\nc\n", "a\nRIGHT\nc\n");
        assert_eq!(merged, "a\nRIGHT\nc\n");
        assert!(conflicts.is_empty());
    }

    #[test]
    fn both_sides_same_change_kept_once() {
        let (merged, conflicts) = merge("a\nb\nc\n", "a\nSAME\nc\n", "a\nSAME\nc\n");
        assert_eq!(merged, "a\nSAME\nc\n");
        assert!(conflicts.is_empty());
    }

    #[test]
    fn independent_changes_combine() {
        let (merged, conflicts) = merge(
            "a\nb\nc\nd\ne\n",
            "a\nB\nc\nd\ne\n",
            "a\nb\nc\nD\ne\n",
        );
        assert_eq!(merged, "a\nB\nc\nD\ne\n");
        assert!(conflicts.is_empty());
    }

    #[test]
    fn conflict_detected_with_markers() {
        let (merged, conflicts) = merge("a\nb\nc\n", "a\nLEFT\nc\n", "a\nRIGHT\nc\n");
        assert_eq!(
            merged,
            "a\n<<<<<<< left\nLEFT\n=======\nRIGHT\n>>>>>>> right\nc\n"
        );
        assert_eq!(conflicts.len(), 1);
        assert_eq!(conflicts[0].start, 1);
        assert_eq!(conflicts[0].base, vec!["b".to_string()]);
        assert_eq!(conflicts[0].left, vec!["LEFT".to_string()]);
        assert_eq!(conflicts[0].right, vec!["RIGHT".to_string()]);
    }

    #[test]
    fn resolve_picks_side_or_inserts_text() {
        let conflict = conflict_of(&["old"], &["mine"], &["theirs"]);
        assert_eq!(resolve(&conflict, "left"), "mine");
        assert_eq!(resolve(&conflict, "right"), "theirs");
        assert_eq!(resolve(&conflict, "base"), "old");
        assert_eq!(resolve(&conflict, "manual fix"), "manual fix");
    }

    #[test]
    fn verify_equal_is_empty() {
        assert!(verify("a\nb\n", "a\nb\n").is_empty());
        assert!(verify("", "").is_empty());
    }

    #[test]
    fn verify_reports_line_differences() {
        assert_eq!(
            verify("a\nx\nc\n", "a\nb\nc\n"),
            vec!["- x".to_string(), "+ b".to_string()]
        );
        assert_eq!(verify("", "a\n"), vec!["+ a".to_string()]);
        assert_eq!(verify("a\n", ""), vec!["- a".to_string()]);
    }

    #[test]
    fn parse_markers_round_trips() {
        let conflict = conflict_of(&[], &["mine", "two"], &["theirs"]);
        let marked = format!("intro\n{}\noutro\n", markers(&conflict));
        let parsed = parse_markers(&marked);
        assert_eq!(parsed.len(), 1);
        assert_eq!(parsed[0].start, 1);
        assert_eq!(parsed[0].left, vec!["mine".to_string(), "two".to_string()]);
        assert_eq!(parsed[0].right, vec!["theirs".to_string()]);
        assert!(parsed[0].base.is_empty());
    }

    #[test]
    fn parse_markers_reads_merge_output() {
        let (merged, conflicts) = merge("a\nb\nc\n", "a\nLEFT\nc\n", "a\nRIGHT\nc\n");
        let parsed = parse_markers(&merged);
        assert_eq!(parsed.len(), 1);
        assert_eq!(parsed[0].start, conflicts[0].start);
        assert_eq!(parsed[0].left, conflicts[0].left);
        assert_eq!(parsed[0].right, conflicts[0].right);
    }

    #[test]
    fn empty_inputs() {
        assert_eq!(merge("", "", ""), (String::new(), Vec::new()));
        assert_eq!(merge("", "", "a"), ("a".to_string(), Vec::new()));

        let (merged, conflicts) = merge("", "a", "b");
        assert_eq!(merged, "<<<<<<< left\na\n=======\nb\n>>>>>>> right");
        assert_eq!(conflicts.len(), 1);
        assert_eq!(conflicts[0].start, 0);
        assert!(conflicts[0].base.is_empty());
    }

    fn conflicting_session() -> Session {
        Session::new("a\nb\nc\n", "a\nLEFT\nc\n", "a\nRIGHT\nc\n")
    }

    fn two_conflict_session() -> Session {
        Session::new(
            "a\nb\nc\nd\ne\n",
            "a\nL1\nc\nL2\ne\n",
            "a\nR1\nc\nR2\ne\n",
        )
    }

    #[test]
    fn session_clean_merge_has_no_conflicts() {
        let session = Session::new("one\ntwo\n", "one\nTWO\n", "one\ntwo\n");
        assert_eq!(session.total(), 0);
        assert!(session.all_resolved());
        assert_eq!(session.merged(), "one\nTWO\n");
        assert_eq!(session.summary(), "0/0 conflicts resolved");
        assert_eq!(session.active(), None);
    }

    #[test]
    fn session_exposes_three_panes_and_active_conflict() {
        let session = conflicting_session();
        assert_eq!(session.pane(Pane::Base), "a\nb\nc\n");
        assert_eq!(session.pane(Pane::Left), "a\nLEFT\nc\n");
        assert_eq!(session.pane(Pane::Right), "a\nRIGHT\nc\n");
        assert_eq!(Pane::Left.label(), "Left (mine)");

        assert_eq!(session.active(), Some(0));
        let hunk = session.active_hunk().expect("active hunk");
        assert_eq!(hunk.conflict.base, vec!["b".to_string()]);
        assert_eq!(hunk.conflict.left, vec!["LEFT".to_string()]);
        assert_eq!(hunk.conflict.right, vec!["RIGHT".to_string()]);
        assert!(hunk.resolution.is_none());
        assert_eq!(session.summary(), "0/1 conflicts resolved");
    }

    #[test]
    fn session_resolve_left_rewrites_the_marker_block() {
        let mut session = conflicting_session();
        assert!(session.has_markers());
        assert!(session.resolve_active("left"));
        assert!(session.all_resolved());
        assert!(!session.has_markers());
        assert_eq!(session.merged(), "a\nLEFT\nc\n");
        assert!(session.verify("a\nLEFT\nc\n").is_empty());
        assert_eq!(session.summary(), "1/1 conflicts resolved");
    }

    #[test]
    fn session_resolve_right_and_base() {
        let mut session = conflicting_session();
        session.resolve_active("right");
        assert_eq!(session.merged(), "a\nRIGHT\nc\n");

        session.reset(0);
        session.resolve_active("base");
        assert_eq!(session.merged(), "a\nb\nc\n");
    }

    #[test]
    fn session_custom_resolution_text() {
        let mut session = conflicting_session();
        session.resolve_active("manual\nfix");
        assert_eq!(session.merged(), "a\nmanual\nfix\nc\n");
        assert!(!session.has_markers());
    }

    #[test]
    fn session_navigates_between_conflicts() {
        let mut session = two_conflict_session();
        assert_eq!(session.total(), 2);
        assert_eq!(session.active(), Some(0));
        assert_eq!(session.next_pending(), Some(1));
        assert_eq!(session.prev_pending(), Some(0));
        // Wrapping from the first unresolved hunk reaches itself after a full
        // turn when nothing else is pending.
        assert_eq!(session.next_pending(), Some(1));
    }

    #[test]
    fn session_partial_and_full_resolution() {
        let mut session = two_conflict_session();
        assert!(session.resolve(0, "left"));
        assert_eq!(session.unresolved(), 1);
        assert!(!session.all_resolved());
        assert!(session.has_markers());
        let partially = session.merged();
        assert!(partially.contains("L1"));
        assert!(partially.contains("<<<<<<< left"));

        session.resolve_all("right");
        assert!(session.all_resolved());
        assert_eq!(session.merged(), "a\nL1\nc\nR2\ne\n");
        assert!(session.verify("a\nL1\nc\nR2\ne\n").is_empty());

        session.reset_all();
        assert_eq!(session.resolved(), 0);
        assert_eq!(session.merged(), session.marked());
    }

    #[test]
    fn session_reset_restores_one_hunk() {
        let mut session = two_conflict_session();
        session.resolve_all("left");
        assert!(session.reset(1));
        assert_eq!(session.resolved(), 1);
        assert_eq!(session.unresolved(), 1);
        assert!(!session.reset(9));
    }

    #[test]
    fn session_select_rejects_out_of_range() {
        let mut session = conflicting_session();
        assert!(!session.select(3));
        assert!(session.select(0));
    }

    #[test]
    fn session_keeps_the_final_newline_bit() {
        let mut session = Session::new("a\nb", "a\nL", "a\nR");
        session.resolve_all("left");
        assert_eq!(session.merged(), "a\nL");

        let mut session = Session::new("a\nb\n", "a\nL\n", "a\nR\n");
        session.resolve_all("left");
        assert_eq!(session.merged(), "a\nL\n");
    }

    #[test]
    fn session_verify_reports_a_wrong_merged_file() {
        let mut session = conflicting_session();
        session.resolve_all("left");
        let differences = session.verify("a\nRIGHT\nc\n");
        assert!(differences.contains(&"- LEFT".to_string()));
        assert!(differences.contains(&"+ RIGHT".to_string()));
    }
}
