//! Line-based diff for the editor's compare view.
//!
//! The LCS table is capped at 2000 lines per side. Two large files would
//! otherwise allocate a quadratic table and freeze the UI; past the cap the
//! common prefix and suffix are kept and the middle is reported as one
//! replaced block.
//!
//! `DiffLine::text` keeps the original line terminator. The edit script is
//! therefore lossless: equal/delete text rebuilds the left input, and
//! equal/insert text rebuilds the right input, including the final newline.

const CONTEXT_LINES: usize = 3;
const MAX_LCS_LINES: usize = 2000;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum DiffKind {
    Equal,
    Insert,
    Delete,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct DiffLine {
    pub kind: DiffKind,
    pub text: String,
    pub left_line: Option<usize>,
    pub right_line: Option<usize>,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Hunk {
    pub left_start: usize,
    pub right_start: usize,
    pub lines: Vec<DiffLine>,
}

/// Build an ordered edit script from `left` to `right`.
pub fn diff_lines(left: &str, right: &str) -> Vec<DiffLine> {
    let left = split_lines(left);
    let right = split_lines(right);
    if left.len() > MAX_LCS_LINES || right.len() > MAX_LCS_LINES {
        diff_prefix_suffix(&left, &right)
    } else {
        diff_lcs(&left, &right)
    }
}

/// Group changed runs into hunks with three lines of context on each side.
pub fn hunks(left: &str, right: &str) -> Vec<Hunk> {
    let lines = diff_lines(left, right);
    let changes: Vec<usize> = lines
        .iter()
        .enumerate()
        .filter(|(_, entry)| entry.kind != DiffKind::Equal)
        .map(|(index, _)| index)
        .collect();
    if changes.is_empty() {
        return Vec::new();
    }

    let mut ranges = Vec::new();
    let mut start = changes[0].saturating_sub(CONTEXT_LINES);
    let mut end = changes[0]
        .saturating_add(CONTEXT_LINES)
        .min(lines.len() - 1);
    for &change in &changes[1..] {
        let next_start = change.saturating_sub(CONTEXT_LINES);
        let next_end = change.saturating_add(CONTEXT_LINES).min(lines.len() - 1);
        // Adjacent context ranges read better as one hunk than two touching ones.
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
            let (left_start, right_start) = starts_at(&lines, start);
            Hunk {
                left_start,
                right_start,
                lines: lines[start..=end].to_vec(),
            }
        })
        .collect()
}

fn split_lines(text: &str) -> Vec<&str> {
    if text.is_empty() {
        return Vec::new();
    }
    // Keep terminators so the edit script can rebuild both inputs byte for byte.
    text.split_inclusive('\n').collect()
}

fn line(
    kind: DiffKind,
    text: &str,
    left_line: Option<usize>,
    right_line: Option<usize>,
) -> DiffLine {
    DiffLine {
        kind,
        text: text.to_string(),
        left_line,
        right_line,
    }
}

fn diff_lcs(left: &[&str], right: &[&str]) -> Vec<DiffLine> {
    let width = right.len() + 1;
    // One flat table keeps the capped path to a single allocation.
    let mut lcs = vec![0u32; (left.len() + 1) * width];
    for i in (0..left.len()).rev() {
        for j in (0..right.len()).rev() {
            let here = i * width + j;
            lcs[here] = if left[i] == right[j] {
                lcs[(i + 1) * width + j + 1] + 1
            } else {
                lcs[(i + 1) * width + j].max(lcs[i * width + j + 1])
            };
        }
    }

    let mut out = Vec::with_capacity(left.len() + right.len());
    let (mut i, mut j) = (0, 0);
    let (mut left_line, mut right_line) = (1, 1);
    while i < left.len() || j < right.len() {
        if i < left.len() && j < right.len() && left[i] == right[j] {
            out.push(line(
                DiffKind::Equal,
                left[i],
                Some(left_line),
                Some(right_line),
            ));
            i += 1;
            j += 1;
            left_line += 1;
            right_line += 1;
        } else if j < right.len()
            && (i == left.len() || lcs[i * width + j + 1] > lcs[(i + 1) * width + j])
        {
            // Insert only when it keeps more LCS lines; on a tie delete first so
            // replacements read as the usual -old +new.
            out.push(line(DiffKind::Insert, right[j], None, Some(right_line)));
            j += 1;
            right_line += 1;
        } else {
            out.push(line(DiffKind::Delete, left[i], Some(left_line), None));
            i += 1;
            left_line += 1;
        }
    }
    out
}

fn diff_prefix_suffix(left: &[&str], right: &[&str]) -> Vec<DiffLine> {
    let mut prefix = 0;
    while prefix < left.len() && prefix < right.len() && left[prefix] == right[prefix] {
        prefix += 1;
    }

    let mut suffix = 0;
    // Never let the suffix overlap what the prefix already consumed.
    while suffix < left.len() - prefix
        && suffix < right.len() - prefix
        && left[left.len() - 1 - suffix] == right[right.len() - 1 - suffix]
    {
        suffix += 1;
    }

    let mut out = Vec::with_capacity(left.len() + right.len());
    for (index, entry) in left.iter().take(prefix).enumerate() {
        out.push(line(
            DiffKind::Equal,
            *entry,
            Some(index + 1),
            Some(index + 1),
        ));
    }
    // One changed block: remove the left middle, then add the right middle.
    for (index, entry) in left
        .iter()
        .enumerate()
        .take(left.len() - suffix)
        .skip(prefix)
    {
        out.push(line(DiffKind::Delete, *entry, Some(index + 1), None));
    }
    for (index, entry) in right
        .iter()
        .enumerate()
        .take(right.len() - suffix)
        .skip(prefix)
    {
        out.push(line(DiffKind::Insert, *entry, None, Some(index + 1)));
    }
    for offset in 0..suffix {
        let left_index = left.len() - suffix + offset;
        let right_index = right.len() - suffix + offset;
        out.push(line(
            DiffKind::Equal,
            left[left_index],
            Some(left_index + 1),
            Some(right_index + 1),
        ));
    }
    out
}

fn starts_at(lines: &[DiffLine], index: usize) -> (usize, usize) {
    // A hunk can begin on an insert or delete, where one side has no line
    // number. Count the lines before it instead of trusting the first entry.
    let left = 1 + lines[..index]
        .iter()
        .filter(|entry| entry.left_line.is_some())
        .count();
    let right = 1 + lines[..index]
        .iter()
        .filter(|entry| entry.right_line.is_some())
        .count();
    (left, right)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn kinds(lines: &[DiffLine]) -> Vec<DiffKind> {
        lines.iter().map(|entry| entry.kind).collect()
    }

    fn left_text(lines: &[DiffLine]) -> String {
        lines
            .iter()
            .filter(|entry| matches!(entry.kind, DiffKind::Equal | DiffKind::Delete))
            .map(|entry| entry.text.as_str())
            .collect()
    }

    fn right_text(lines: &[DiffLine]) -> String {
        lines
            .iter()
            .filter(|entry| matches!(entry.kind, DiffKind::Equal | DiffKind::Insert))
            .map(|entry| entry.text.as_str())
            .collect()
    }

    fn assert_lossless(left: &str, right: &str) {
        let script = diff_lines(left, right);
        assert_eq!(left_text(&script), left);
        assert_eq!(right_text(&script), right);
    }

    #[test]
    fn identical_text_is_all_equal() {
        let text = "alpha\nβeta\n";
        let script = diff_lines(text, text);
        assert_eq!(script.len(), 2);
        assert!(script.iter().all(|entry| entry.kind == DiffKind::Equal));
        assert_eq!(script[0].left_line, Some(1));
        assert_eq!(script[0].right_line, Some(1));
        assert_eq!(script[1].left_line, Some(2));
        assert_eq!(script[1].right_line, Some(2));
        assert!(hunks(text, text).is_empty());
        assert_lossless(text, text);
    }

    #[test]
    fn pure_insert_has_only_a_right_line() {
        let left = "a\nb\n";
        let right = "a\nx\nb\n";
        let script = diff_lines(left, right);
        assert_eq!(
            kinds(&script),
            vec![DiffKind::Equal, DiffKind::Insert, DiffKind::Equal]
        );
        let inserted = &script[1];
        assert_eq!(inserted.text, "x\n");
        assert_eq!(inserted.left_line, None);
        assert_eq!(inserted.right_line, Some(2));
        assert_lossless(left, right);
    }

    #[test]
    fn pure_delete_has_only_a_left_line() {
        let left = "a\nx\nb\n";
        let right = "a\nb\n";
        let script = diff_lines(left, right);
        assert_eq!(
            kinds(&script),
            vec![DiffKind::Equal, DiffKind::Delete, DiffKind::Equal]
        );
        let deleted = &script[1];
        assert_eq!(deleted.text, "x\n");
        assert_eq!(deleted.left_line, Some(2));
        assert_eq!(deleted.right_line, None);
        assert_lossless(left, right);
    }

    #[test]
    fn replacement_is_delete_then_insert() {
        let left = "one\ntwo\nthree\n";
        let right = "one\nTWO\nthree\n";
        let script = diff_lines(left, right);
        assert_eq!(
            kinds(&script),
            vec![
                DiffKind::Equal,
                DiffKind::Delete,
                DiffKind::Insert,
                DiffKind::Equal
            ]
        );
        assert_eq!(script[1].text, "two\n");
        assert_eq!(script[1].left_line, Some(2));
        assert_eq!(script[1].right_line, None);
        assert_eq!(script[2].text, "TWO\n");
        assert_eq!(script[2].left_line, None);
        assert_eq!(script[2].right_line, Some(2));
        assert_lossless(left, right);
    }

    #[test]
    fn empty_sides_are_safe_and_one_based() {
        assert!(diff_lines("", "").is_empty());
        assert!(hunks("", "").is_empty());

        let inserted = diff_lines("", "first\nsecond");
        assert_eq!(inserted.len(), 2);
        assert!(inserted
            .iter()
            .all(|entry| entry.kind == DiffKind::Insert && entry.left_line.is_none()));
        assert_eq!(inserted[0].right_line, Some(1));
        assert_eq!(inserted[1].right_line, Some(2));
        assert_lossless("", "first\nsecond");

        let removed = diff_lines("first\nsecond", "");
        assert_eq!(removed.len(), 2);
        assert!(removed
            .iter()
            .all(|entry| entry.kind == DiffKind::Delete && entry.right_line.is_none()));
        assert_eq!(removed[0].left_line, Some(1));
        assert_eq!(removed[1].left_line, Some(2));
        assert_lossless("first\nsecond", "");

        let insert_hunk = hunks("", "only\n");
        assert_eq!(insert_hunk.len(), 1);
        assert_eq!(insert_hunk[0].left_start, 1);
        assert_eq!(insert_hunk[0].right_start, 1);
    }

    #[test]
    fn separated_changes_get_separate_hunks_with_context() {
        let left: String = (1..=20).map(|n| format!("line {n}\n")).collect();
        let right = left
            .replace("line 2\n", "changed 2\n")
            .replace("line 15\n", "changed 15\n");
        let grouped = hunks(&left, &right);
        assert_eq!(grouped.len(), 2);

        assert_eq!(grouped[0].left_start, 1);
        assert_eq!(grouped[0].right_start, 1);
        assert_eq!(
            grouped[0]
                .lines
                .iter()
                .filter(|entry| entry.kind == DiffKind::Equal)
                .count(),
            4
        );
        assert_eq!(grouped[0].lines.last().unwrap().text, "line 5\n");

        assert_eq!(grouped[1].left_start, 12);
        assert_eq!(grouped[1].right_start, 12);
        assert_eq!(
            grouped[1]
                .lines
                .iter()
                .filter(|entry| entry.kind == DiffKind::Equal)
                .count(),
            6
        );
        assert_eq!(grouped[1].lines.first().unwrap().text, "line 12\n");

        assert_lossless(&left, &right);
    }

    #[test]
    fn unicode_lines_keep_character_boundaries() {
        let left = "café\n🌍 line\nβ\n";
        let right = "café\n🌍 changed\nβ\n";
        let script = diff_lines(left, right);
        assert_eq!(
            kinds(&script),
            vec![
                DiffKind::Equal,
                DiffKind::Delete,
                DiffKind::Insert,
                DiffKind::Equal
            ]
        );
        assert_eq!(script[1].left_line, Some(2));
        assert_eq!(script[2].right_line, Some(2));
        assert!(script[2].text.contains('🌍'));
        assert_lossless(left, right);
    }

    #[test]
    fn large_inputs_use_the_bounded_path() {
        let left: String = (0..MAX_LCS_LINES + 5)
            .map(|n| format!("line {n}\n"))
            .collect();
        let right = left.replace("line 1000\n", "changed 1000\n");
        let script = diff_lines(&left, &right);
        assert_eq!(
            script
                .iter()
                .filter(|entry| entry.kind == DiffKind::Delete)
                .count(),
            1
        );
        assert_eq!(
            script
                .iter()
                .filter(|entry| entry.kind == DiffKind::Insert)
                .count(),
            1
        );
        assert_eq!(
            script
                .iter()
                .filter(|entry| entry.kind == DiffKind::Equal)
                .count(),
            MAX_LCS_LINES + 4
        );
        assert_lossless(&left, &right);
    }
}
