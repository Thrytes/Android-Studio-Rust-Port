//! Restore focus after popup dismissal.
//!
//! An editor popup (completion list, parameter hint) takes keyboard focus while
//! it is open. Dismissing it with Escape must hand focus back to the editor at
//! the exact selection that was active before the popup appeared, so the user
//! keeps typing where they left off.
//!
//! All offsets are character offsets (Unicode scalar values), not bytes, so
//! they line up with how the editor counts columns.

/// A text selection: `start..end` as character offsets.
///
/// A collapsed selection (caret) has `start == end`.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Selection {
    pub start: usize,
    pub end: usize,
}

/// Reads every `start-end` range in `text`, sorted by start.
///
/// The input is free-form, so the same parser handles a raw range list
/// (`4-10, 20-25`) and a summary produced by [`summary`]. Anything that is not
/// part of a range is skipped.
pub fn parse(text: &str) -> Vec<Selection> {
    let chars: Vec<char> = text.chars().collect();
    let mut selections = Vec::new();
    let mut i = 0;
    while i < chars.len() {
        let Some(start) = number_at(&chars, i) else {
            i += 1;
            continue;
        };
        // A range needs `-` immediately followed by a second number.
        let dash = i + digit_count(&chars, i);
        if dash < chars.len() && chars[dash] == '-' {
            if let Some(end) = number_at(&chars, dash + 1) {
                let end_at = dash + 1 + digit_count(&chars, dash + 1);
                selections.push(Selection { start, end });
                i = end_at;
                continue;
            }
        }
        i += digit_count(&chars, i);
    }
    // Sorted by start so callers can treat the list as document order.
    selections.sort_by_key(|selection| selection.start);
    selections
}

/// State after a popup key press: `(popup_open, selection)`.
///
/// Escape closes the popup and restores `selection`; any other key leaves the
/// popup state alone. Either way the selection is returned unchanged, since the
/// popup itself never edits the document.
pub fn popup_state(popup_open: bool, selection: &Selection, escape: bool) -> (bool, Selection) {
    if escape {
        (false, selection.clone())
    } else {
        (popup_open, selection.clone())
    }
}

/// Clamp a remembered selection to a document of `len` characters.
///
/// The document may shrink while a popup is open (external edit, undo);
/// restoring an out-of-range selection would panic on the next edit, so both
/// ends are clamped and the order fixed low..high.
pub fn restored(len: usize, selection: &Selection) -> Selection {
    let mut start = selection.start.min(len);
    let mut end = selection.end.min(len);
    if start > end {
        std::mem::swap(&mut start, &mut end);
    }
    Selection { start, end }
}

/// Replaces the selected range with `typed`, returning the new text.
///
/// A collapsed selection inserts at the caret. The range is clamped to the
/// document and ordered low..high first, because the document may have changed
/// while the popup was open.
pub fn resume_typing(text: &str, selection: &Selection, typed: &str) -> String {
    let chars: Vec<char> = text.chars().collect();
    let Selection { start, end } = restored(chars.len(), selection);
    let mut out = String::with_capacity(text.len() + typed.len());
    out.extend(&chars[..start]);
    out.push_str(typed);
    out.extend(&chars[end..]);
    out
}

/// Whether two selections cover the same range.
pub fn same(a: &Selection, b: &Selection) -> bool {
    a.start == b.start && a.end == b.end
}

/// One-line label, e.g. `2 selection(s): 0-3, 4-10`.
pub fn summary(selections: &[Selection]) -> String {
    let ranges: Vec<String> = selections
        .iter()
        .map(|selection| format!("{}-{}", selection.start, selection.end))
        .collect();
    format!("{} selection(s): {}", selections.len(), ranges.join(", "))
}

/// Number starting at `chars[i]`, if that position is a digit.
fn number_at(chars: &[char], i: usize) -> Option<usize> {
    let mut value = 0usize;
    let mut found = false;
    for &c in &chars[i..] {
        let Some(digit) = c.to_digit(10) else { break };
        value = value * 10 + digit as usize;
        found = true;
    }
    found.then_some(value)
}

/// Length of the digit run starting at `chars[i]`.
fn digit_count(chars: &[char], i: usize) -> usize {
    chars[i..].iter().take_while(|c| c.is_ascii_digit()).count()
}

#[cfg(test)]
mod tests {
    use super::*;

    fn selection(start: usize, end: usize) -> Selection {
        Selection { start, end }
    }

    #[test]
    fn parse_one_range() {
        assert_eq!(parse("4-10"), vec![selection(4, 10)]);
    }

    #[test]
    fn parse_sorted_by_start() {
        let parsed = parse("20-24, 4-10");
        assert_eq!(parsed, vec![selection(4, 10), selection(20, 24)]);
    }

    #[test]
    fn escape_closes_popup() {
        let (open, _) = popup_state(true, &selection(3, 7), true);
        assert!(!open);
    }

    #[test]
    fn escape_keeps_selection() {
        let original = selection(3, 7);
        let (_, restored) = popup_state(true, &original, true);
        assert!(same(&original, &restored));
    }

    #[test]
    fn no_escape_keeps_popup() {
        let (open, kept) = popup_state(true, &selection(3, 7), false);
        assert!(open);
        assert_eq!(kept, selection(3, 7));
    }

    #[test]
    fn resume_typing_replaces_selection() {
        assert_eq!(
            resume_typing("hello world", &selection(6, 11), "there"),
            "hello there"
        );
    }

    #[test]
    fn resume_inserts_when_collapsed() {
        assert_eq!(resume_typing("abcd", &selection(2, 2), "XY"), "abXYcd");
    }

    #[test]
    fn same_true_and_false() {
        assert!(same(&selection(1, 4), &selection(1, 4)));
        assert!(!same(&selection(1, 4), &selection(1, 5)));
        assert!(!same(&selection(1, 4), &selection(2, 4)));
    }

    #[test]
    fn summary_lists_ranges() {
        assert_eq!(
            summary(&[selection(0, 3), selection(4, 10)]),
            "2 selection(s): 0-3, 4-10"
        );
    }

    #[test]
    fn empty_text() {
        assert!(parse("").is_empty());
        assert_eq!(summary(&[]), "0 selection(s): ");
        assert_eq!(resume_typing("", &selection(0, 0), "hi"), "hi");
    }

    #[test]
    fn restored_clamps_a_stale_selection() {
        assert_eq!(restored(5, &selection(2, 4)), selection(2, 4));
        assert_eq!(restored(3, &selection(2, 9)), selection(2, 3));
        // A reversed range is ordered before it is used.
        assert_eq!(restored(3, &selection(4, 1)), selection(1, 3));
        // Typing after the document shrank cannot index past the text.
        assert_eq!(resume_typing("abc", &selection(2, 9), "X"), "abX");
    }

    #[test]
    fn unicode_offsets_are_characters() {
        // `é` is one character but two bytes: byte indexing would corrupt it.
        let text = "héllo wörld";
        assert_eq!(
            resume_typing(text, &selection(1, 5), "i"),
            "hi wörld"
        );
    }
}
