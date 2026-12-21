//! AI-assisted code editing: parse, preview and selectively apply proposals.
//!
//! No model provider is called here. The module only understands proposals as
//! text, previews their diffs and applies the ones the developer selected.
//! Offsets are character offsets, so multi-byte text is edited at the right
//! place without byte slicing.

use std::collections::HashSet;

/// One proposed replacement in a file.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct EditProposal {
    pub path: String,
    /// First character offset replaced by `replacement`.
    pub start: usize,
    /// End character offset (exclusive).
    pub end: usize,
    pub replacement: String,
    /// Why the edit is proposed; empty when the listing has no comment.
    pub rationale: String,
}

/// Parse proposal lines of the form `path [12..30] -> new text # why`.
///
/// Blank and malformed lines are skipped so a listing can carry headers or
/// notes between proposals. The result is sorted by path, then by start.
pub fn parse(text: &str) -> Vec<EditProposal> {
    let mut proposals: Vec<EditProposal> = text.lines().filter_map(parse_line).collect();
    proposals.sort_by(|left, right| {
        left.path
            .cmp(&right.path)
            .then_with(|| left.start.cmp(&right.start))
    });
    proposals
}

/// Parse one proposal line, trying each `[` because a path may contain one.
fn parse_line(line: &str) -> Option<EditProposal> {
    let line = line.trim();
    if line.is_empty() {
        return None;
    }
    for (open, _) in line.match_indices('[') {
        if let Some(proposal) = parse_from_open(line, open) {
            return Some(proposal);
        }
    }
    None
}

/// Parse the range and replacement that start at the `[` at `open`.
fn parse_from_open(line: &str, open: usize) -> Option<EditProposal> {
    let path = line[..open].trim_end();
    // Require the documented space before the range; otherwise `foo[1..2]`
    // would treat a bracket belonging to the path as the edit range.
    if path.is_empty() || !ends_with_whitespace(&line[..open]) {
        return None;
    }

    let after_open = &line[open + 1..];
    let close = after_open.find(']')?;
    let (start, end) = after_open[..close].split_once("..")?;
    let start = start.trim().parse().ok()?;
    let end = end.trim().parse().ok()?;

    let rest = after_open[close + 1..].trim_start();
    let rest = rest.strip_prefix("->")?.trim_start();
    let (replacement, rationale) = split_rationale(rest);

    Some(EditProposal {
        path: path.to_string(),
        start,
        end,
        replacement: replacement.to_string(),
        rationale,
    })
}

/// Split `new text # why` into the replacement and its optional rationale.
fn split_rationale(rest: &str) -> (&str, String) {
    // A `#` starts the rationale only at the start or after whitespace, and
    // only when it is followed by whitespace or the end. That keeps a
    // replacement such as `#[derive(Debug)]` intact.
    for (index, ch) in rest.char_indices() {
        if ch != '#' {
            continue;
        }
        let before = &rest[..index];
        let after = rest[index + 1..].chars().next();
        let starts_comment = (index == 0 || ends_with_whitespace(before))
            && after.is_none_or(char::is_whitespace);
        if starts_comment {
            return (before.trim_end(), rest[index + 1..].trim().to_string());
        }
    }
    (rest.trim_end(), String::new())
}

/// Whether the last character exists and is whitespace.
fn ends_with_whitespace(text: &str) -> bool {
    text.chars().next_back().is_some_and(char::is_whitespace)
}

/// Check that `start <= end <= text_len`.
pub fn validate(proposal: &EditProposal, text_len: usize) -> Result<(), String> {
    if proposal.start > proposal.end {
        return Err(format!(
            "{}: start {} is after end {}",
            proposal.path, proposal.start, proposal.end
        ));
    }
    if proposal.end > text_len {
        return Err(format!(
            "{}: range {}..{} is past text length {}",
            proposal.path, proposal.start, proposal.end, text_len
        ));
    }
    Ok(())
}

/// Select proposals by index, returned in proposal order.
///
/// Out-of-range and repeated indices are ignored so a UI selection cannot
/// duplicate an edit or address a proposal that disappeared.
pub fn accepted<'a>(
    proposals: &'a [EditProposal],
    selected: &[usize],
) -> Vec<&'a EditProposal> {
    let mut chosen = vec![false; proposals.len()];
    for &index in selected {
        if let Some(slot) = chosen.get_mut(index) {
            *slot = true;
        }
    }
    proposals
        .iter()
        .zip(chosen)
        .filter_map(|(proposal, is_chosen)| is_chosen.then_some(proposal))
        .collect()
}

/// Apply all proposals to `text`, rejecting invalid ranges and overlaps.
///
/// Edits are applied from the end so offsets before each edit stay valid.
pub fn apply(text: &str, proposals: &[EditProposal]) -> Result<String, String> {
    // Character offset -> byte offset. The final entry is the end of the text.
    let mut boundaries: Vec<usize> = text.char_indices().map(|(byte, _)| byte).collect();
    boundaries.push(text.len());
    let text_len = boundaries.len() - 1;

    for proposal in proposals {
        validate(proposal, text_len)?;
    }

    let mut order: Vec<usize> = (0..proposals.len()).collect();
    order.sort_by(|&left, &right| {
        proposals[left]
            .start
            .cmp(&proposals[right].start)
            .then_with(|| proposals[left].end.cmp(&proposals[right].end))
    });

    for pair in order.windows(2) {
        let left = &proposals[pair[0]];
        let right = &proposals[pair[1]];
        // Half-open ranges: touching edits are fine, sharing a character is
        // not. Two edits at the same offset have no stable order, so they are
        // treated as overlapping even when both are insertions.
        if left.start == right.start || left.end > right.start {
            return Err(format!(
                "{} [{}..{}] overlaps {} [{}..{}]",
                left.path, left.start, left.end, right.path, right.start, right.end
            ));
        }
    }

    let mut out = text.to_string();
    for &index in order.iter().rev() {
        let proposal = &proposals[index];
        // validate() bounded both offsets, so both boundary lookups succeed.
        let start = boundaries[proposal.start];
        let end = boundaries[proposal.end];
        out.replace_range(start..end, &proposal.replacement);
    }
    Ok(out)
}

/// Render one proposal as `- old chunk` / `+ new chunk` preview lines.
///
/// An invalid range has no meaningful preview, so the result is empty;
/// call [`validate`] first when the caller needs the reason.
pub fn diff_preview(proposal: &EditProposal, original: &str) -> Vec<String> {
    if validate(proposal, original.chars().count()).is_err() {
        return Vec::new();
    }
    let old: String = original
        .chars()
        .skip(proposal.start)
        .take(proposal.end - proposal.start)
        .collect();
    vec![format!("- {old}"), format!("+ {}", proposal.replacement)]
}

/// One-line count such as `5 proposal(s), 2 selected in 3 file(s)`.
pub fn summary(proposals: &[EditProposal], selected: &[usize]) -> String {
    let files: HashSet<&str> = proposals
        .iter()
        .map(|proposal| proposal.path.as_str())
        .collect();
    let selected = accepted(proposals, selected).len();
    format!(
        "{} proposal(s), {} selected in {} file(s)",
        proposals.len(),
        selected,
        files.len()
    )
}

#[cfg(test)]
mod tests {
    use super::*;

    fn edit(
        path: &str,
        start: usize,
        end: usize,
        replacement: &str,
        rationale: &str,
    ) -> EditProposal {
        EditProposal {
            path: path.to_string(),
            start,
            end,
            replacement: replacement.to_string(),
            rationale: rationale.to_string(),
        }
    }

    #[test]
    fn parse_one() {
        let proposals = parse("src/main.rs [12..30] -> let x = 2; # keeps types");
        assert_eq!(
            proposals,
            vec![edit("src/main.rs", 12, 30, "let x = 2;", "keeps types")]
        );
    }

    #[test]
    fn parse_two_sorted() {
        let text = "src/B.kt [10..12] -> b\n\
                    src/A.kt [8..9] -> a2\n\
                    src/A.kt [1..2] -> a1";
        assert_eq!(
            parse(text),
            vec![
                edit("src/A.kt", 1, 2, "a1", ""),
                edit("src/A.kt", 8, 9, "a2", ""),
                edit("src/B.kt", 10, 12, "b", ""),
            ]
        );
    }

    #[test]
    fn rationale_is_optional() {
        assert_eq!(
            parse("src/A.kt [3..4] -> z"),
            vec![edit("src/A.kt", 3, 4, "z", "")]
        );
    }

    #[test]
    fn empty_replacement() {
        assert_eq!(
            parse("src/A.kt [2..4] -> # delete stale call"),
            vec![edit("src/A.kt", 2, 4, "", "delete stale call")]
        );
        assert_eq!(
            parse("src/A.kt [2..4] ->"),
            vec![edit("src/A.kt", 2, 4, "", "")]
        );
    }

    #[test]
    fn validate_ok_and_out_of_range() {
        let proposal = edit("src/A.kt", 2, 4, "x", "");
        assert_eq!(validate(&proposal, 4), Ok(()));
        assert!(validate(&proposal, 3).is_err());
        assert!(validate(&edit("src/A.kt", 4, 3, "x", ""), 4).is_err());
    }

    #[test]
    fn accepted_indices() {
        let proposals = vec![
            edit("src/A.kt", 0, 1, "a", ""),
            edit("src/B.kt", 0, 1, "b", ""),
            edit("src/C.kt", 0, 1, "c", ""),
        ];
        assert_eq!(
            accepted(&proposals, &[2, 0, 2, 9]),
            vec![&proposals[0], &proposals[2]]
        );
    }

    #[test]
    fn apply_one() {
        let proposals = vec![edit("src/A.kt", 6, 11, "rust", "")];
        assert_eq!(apply("hello world", &proposals).unwrap(), "hello rust");
    }

    #[test]
    fn apply_two_non_overlapping() {
        // Deliberately out of order: apply() sorts and edits from the end.
        let proposals = vec![
            edit("src/B.kt", 4, 6, "Z", ""),
            edit("src/A.kt", 0, 2, "XY", ""),
        ];
        assert_eq!(apply("abcdef", &proposals).unwrap(), "XYcdZ");
    }

    #[test]
    fn overlap_is_rejected() {
        let proposals = vec![
            edit("src/A.kt", 1, 4, "x", ""),
            edit("src/B.kt", 3, 5, "y", ""),
        ];
        assert!(apply("abcdef", &proposals).is_err());
    }

    #[test]
    fn diff_preview_lines() {
        let proposal = edit("src/A.kt", 6, 11, "rust", "");
        assert_eq!(
            diff_preview(&proposal, "hello world"),
            vec!["- world", "+ rust"]
        );
    }

    #[test]
    fn summary_counts() {
        let proposals = vec![
            edit("src/A.kt", 0, 1, "a", ""),
            edit("src/A.kt", 2, 3, "b", ""),
            edit("src/B.kt", 0, 1, "c", ""),
            edit("src/B.kt", 2, 3, "d", ""),
            edit("src/C.kt", 0, 1, "e", ""),
        ];
        assert_eq!(
            summary(&proposals, &[1, 4]),
            "5 proposal(s), 2 selected in 3 file(s)"
        );
    }

    #[test]
    fn empty_inputs() {
        assert!(parse("").is_empty());
        assert_eq!(apply("", &[]).unwrap(), "");
        assert!(accepted(&[], &[]).is_empty());
        assert_eq!(summary(&[], &[]), "0 proposal(s), 0 selected in 0 file(s)");
    }

    #[test]
    fn offsets_are_characters_not_bytes() {
        let text = "aé😀z";
        let proposal = edit("src/A.kt", 1, 3, "X", "");
        assert_eq!(apply(text, std::slice::from_ref(&proposal)).unwrap(), "aXz");
        assert_eq!(diff_preview(&proposal, text), vec!["- é😀", "+ X"]);
    }
}
