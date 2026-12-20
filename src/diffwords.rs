//! Word-level diff for the compare view.
//!
//! The line diff lives in `diff.rs`; this module narrows a changed line down to
//! words. `diff` splits both sides into words and whitespace runs, then walks a
//! longest-common-subsequence table to build an edit script. Tokens keep their
//! exact text, so `Equal`/`Delete` rebuilds the left input and `Equal`/`Insert`
//! rebuilds the right input.

/// One token of the edit script, with its original text.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum WordChange {
    Equal(String),
    Insert(String),
    Delete(String),
}

/// Build an ordered word-level edit script from `left` to `right`.
pub fn diff(left: &str, right: &str) -> Vec<WordChange> {
    let left = tokenize(left);
    let right = tokenize(right);
    let lcs = lcs_table(&left, &right);
    merge(walk(&left, &right, &lcs))
}

/// Share of characters that were inserted or deleted, over all characters.
///
/// Returns `0.0` when there is nothing to compare, so an empty diff never
/// reads as fully changed.
pub fn changed_ratio(changes: &[WordChange]) -> f32 {
    let mut changed = 0usize;
    let mut total = 0usize;
    for change in changes {
        let text = match change {
            WordChange::Equal(text) => text,
            WordChange::Insert(text) | WordChange::Delete(text) => {
                changed += text.chars().count();
                text
            }
        };
        total += text.chars().count();
    }
    if total == 0 {
        0.0
    } else {
        changed as f32 / total as f32
    }
}

/// Render the script with inline markers for the compare view.
pub fn render(changes: &[WordChange]) -> String {
    let mut out = String::new();
    for change in changes {
        match change {
            WordChange::Equal(text) => out.push_str(text),
            WordChange::Delete(text) => {
                out.push_str("[-");
                out.push_str(text);
                out.push_str("-]");
            }
            WordChange::Insert(text) => {
                out.push_str("{+");
                out.push_str(text);
                out.push_str("+}");
            }
        }
    }
    out
}

/// Render both sides with markers only around their changed text.
pub fn render_sides(left: &str, right: &str) -> (String, String) {
    let mut left_out = String::new();
    let mut right_out = String::new();
    for change in diff(left, right) {
        match change {
            WordChange::Equal(text) => {
                left_out.push_str(&text);
                right_out.push_str(&text);
            }
            WordChange::Delete(text) => {
                left_out.push_str("[-");
                left_out.push_str(&text);
                left_out.push_str("-]");
            }
            WordChange::Insert(text) => {
                right_out.push_str("{+");
                right_out.push_str(&text);
                right_out.push_str("+}");
            }
        }
    }
    (left_out, right_out)
}

/// Which input a changed span belongs to.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Side {
    Left,
    Right,
}

/// One changed span as byte offsets `[start, end)` in its side's text.
///
/// Byte offsets (not characters) so a caller can slice the original string
/// directly, e.g. for egui's text layouter.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Span {
    pub side: Side,
    pub start: usize,
    pub end: usize,
}

/// Changed spans for both sides, in the order the script reaches them.
pub fn spans(changes: &[WordChange]) -> Vec<Span> {
    let mut spans = Vec::new();
    let mut left = 0usize;
    let mut right = 0usize;
    for change in changes {
        match change {
            WordChange::Equal(text) => {
                left += text.len();
                right += text.len();
            }
            WordChange::Delete(text) => {
                spans.push(Span {
                    side: Side::Left,
                    start: left,
                    end: left + text.len(),
                });
                left += text.len();
            }
            WordChange::Insert(text) => {
                spans.push(Span {
                    side: Side::Right,
                    start: right,
                    end: right + text.len(),
                });
                right += text.len();
            }
        }
    }
    spans
}

/// True when the script changes anything.
pub fn has_changes(changes: &[WordChange]) -> bool {
    changes
        .iter()
        .any(|change| !matches!(change, WordChange::Equal(_)))
}

/// Split into word runs and whitespace runs, keeping every byte.
///
/// Whitespace is its own token so spacing changes stay visible in the diff
/// instead of being glued onto a word.
fn tokenize(text: &str) -> Vec<&str> {
    let mut tokens = Vec::new();
    let mut start = 0;
    let mut previous_was_space = None;
    for (index, ch) in text.char_indices() {
        let is_space = ch.is_whitespace();
        if previous_was_space == Some(!is_space) {
            tokens.push(&text[start..index]);
            start = index;
        }
        previous_was_space = Some(is_space);
    }
    if start < text.len() {
        tokens.push(&text[start..]);
    }
    tokens
}

/// Longest-common-subsequence lengths for every suffix pair.
///
/// One flat table keeps the whole diff to a single allocation.
fn lcs_table(left: &[&str], right: &[&str]) -> Vec<u32> {
    let width = right.len() + 1;
    let mut table = vec![0u32; (left.len() + 1) * width];
    for i in (0..left.len()).rev() {
        for j in (0..right.len()).rev() {
            let here = i * width + j;
            table[here] = if left[i] == right[j] {
                table[(i + 1) * width + j + 1] + 1
            } else {
                table[(i + 1) * width + j].max(table[i * width + j + 1])
            };
        }
    }
    table
}

/// Walk the LCS table into a raw edit script.
fn walk(left: &[&str], right: &[&str], lcs: &[u32]) -> Vec<WordChange> {
    let width = right.len() + 1;
    let mut out = Vec::with_capacity(left.len() + right.len());
    let (mut i, mut j) = (0, 0);
    while i < left.len() || j < right.len() {
        if i < left.len() && j < right.len() && left[i] == right[j] {
            out.push(WordChange::Equal(left[i].to_string()));
            i += 1;
            j += 1;
        } else if j < right.len()
            && (i == left.len() || lcs[i * width + j + 1] > lcs[(i + 1) * width + j])
        {
            // Insert only when it keeps more LCS tokens; on a tie delete first
            // so replacements read as the usual -old +new.
            out.push(WordChange::Insert(right[j].to_string()));
            j += 1;
        } else {
            out.push(WordChange::Delete(left[i].to_string()));
            i += 1;
        }
    }
    out
}

/// Join neighbouring tokens of the same kind.
///
/// The raw LCS walk can emit several one-token deletes in a row; the UI wants
/// one contiguous run per kind.
fn merge(changes: Vec<WordChange>) -> Vec<WordChange> {
    let mut out: Vec<WordChange> = Vec::new();
    for change in changes {
        match (out.last_mut(), change) {
            (Some(WordChange::Equal(previous)), WordChange::Equal(text))
            | (Some(WordChange::Insert(previous)), WordChange::Insert(text))
            | (Some(WordChange::Delete(previous)), WordChange::Delete(text)) => {
                previous.push_str(&text);
            }
            (_, change) => out.push(change),
        }
    }
    out
}

#[cfg(test)]
mod tests {
    use super::*;

    fn left_text(changes: &[WordChange]) -> String {
        changes
            .iter()
            .filter_map(|change| match change {
                WordChange::Equal(text) | WordChange::Delete(text) => Some(text.as_str()),
                WordChange::Insert(_) => None,
            })
            .collect()
    }

    fn right_text(changes: &[WordChange]) -> String {
        changes
            .iter()
            .filter_map(|change| match change {
                WordChange::Equal(text) | WordChange::Insert(text) => Some(text.as_str()),
                WordChange::Delete(_) => None,
            })
            .collect()
    }

    #[test]
    fn identical_text_is_one_equal() {
        let text = "hello  world\n";
        assert_eq!(diff(text, text), vec![WordChange::Equal(text.to_string())]);
    }

    #[test]
    fn one_word_replaced() {
        assert_eq!(
            diff("the quick fox", "the slow fox"),
            vec![
                WordChange::Equal("the ".into()),
                WordChange::Delete("quick".into()),
                WordChange::Insert("slow".into()),
                WordChange::Equal(" fox".into()),
            ]
        );
    }

    #[test]
    fn insertion_only() {
        assert_eq!(
            diff("one two", "one big two"),
            vec![
                WordChange::Equal("one ".into()),
                WordChange::Insert("big ".into()),
                WordChange::Equal("two".into()),
            ]
        );
    }

    #[test]
    fn deletion_only() {
        assert_eq!(
            diff("one big two", "one two"),
            vec![
                WordChange::Equal("one ".into()),
                WordChange::Delete("big ".into()),
                WordChange::Equal("two".into()),
            ]
        );
    }

    #[test]
    fn whitespace_is_preserved() {
        let changes = diff("a\tb\n", "a b\n");
        assert_eq!(left_text(&changes), "a\tb\n");
        assert_eq!(right_text(&changes), "a b\n");
        assert!(changes
            .iter()
            .any(|change| matches!(change, WordChange::Delete(text) if text == "\t")));
    }

    #[test]
    fn edit_script_reconstructs_both_sides() {
        let cases = [
            ("", ""),
            ("same", "same"),
            ("alpha beta", "alpha gamma beta"),
            ("one two three", "one three"),
            ("café 🌍\n", "café 世界\n"),
            ("  leading", "leading  "),
        ];
        for (left, right) in cases {
            let changes = diff(left, right);
            assert_eq!(left_text(&changes), left);
            assert_eq!(right_text(&changes), right);
        }
    }

    #[test]
    fn changed_ratio_spans_zero_to_one() {
        assert_eq!(changed_ratio(&[]), 0.0);
        assert_eq!(changed_ratio(&diff("abc", "abc")), 0.0);
        assert_eq!(changed_ratio(&diff("abc", "xyz")), 1.0);
        assert_eq!(changed_ratio(&diff("a X", "a Y")), 0.5);
    }

    #[test]
    fn unicode_stays_on_character_boundaries() {
        let changes = diff("héllo 世界", "héllo 🌍");
        assert_eq!(left_text(&changes), "héllo 世界");
        assert_eq!(right_text(&changes), "héllo 🌍");
        assert_eq!(
            changes,
            vec![
                WordChange::Equal("héllo ".into()),
                WordChange::Delete("世界".into()),
                WordChange::Insert("🌍".into()),
            ]
        );
    }

    #[test]
    fn render_marks_changes() {
        let changes = vec![
            WordChange::Equal("keep ".into()),
            WordChange::Delete("old".into()),
            WordChange::Insert("new".into()),
        ];
        assert_eq!(render(&changes), "keep [-old-]{+new+}");
    }

    #[test]
    fn render_sides_marks_each_side() {
        assert_eq!(
            render_sides("the quick fox", "the slow fox"),
            (
                "the [-quick-] fox".to_string(),
                "the {+slow+} fox".to_string()
            )
        );
        assert_eq!(
            render_sides("same", "same"),
            ("same".to_string(), "same".to_string())
        );
    }

    #[test]
    fn spans_cover_the_changed_bytes() {
        let spans = spans(&diff("the quick fox", "the slow fox"));
        assert_eq!(
            spans,
            vec![
                Span {
                    side: Side::Left,
                    start: 4,
                    end: 9
                },
                Span {
                    side: Side::Right,
                    start: 4,
                    end: 8
                },
            ]
        );
    }

    #[test]
    fn spans_are_byte_offsets_for_unicode() {
        // "héllo " is 7 bytes; 世界 is 6 bytes and 🌍 is 4.
        let spans = spans(&diff("héllo 世界", "héllo 🌍"));
        assert_eq!(
            spans,
            vec![
                Span {
                    side: Side::Left,
                    start: 7,
                    end: 13
                },
                Span {
                    side: Side::Right,
                    start: 7,
                    end: 11
                },
            ]
        );
    }

    #[test]
    fn spans_slice_back_to_the_changed_text() {
        let left = "alpha beta gamma";
        let right = "alpha X gamma";
        let changes = diff(left, right);
        let spans = spans(&changes);
        assert_eq!(&left[spans[0].start..spans[0].end], "beta");
        assert_eq!(&right[spans[1].start..spans[1].end], "X");
    }

    #[test]
    fn spans_and_has_changes_on_equal_text() {
        let changes = diff("same", "same");
        assert!(spans(&changes).is_empty());
        assert!(!has_changes(&changes));
        assert!(has_changes(&diff("a", "b")));
    }
}
