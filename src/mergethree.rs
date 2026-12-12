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
}
