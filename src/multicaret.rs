//! Multiple carets: several independent cursors and selections in one document.
//!
//! The editor keeps a single primary caret and anchor. Multi-caret editing
//! needs a headless model of the whole caret set so the GUI can add carets,
//! drop one, type into all of them at once and still end up with valid offsets.
//! This module therefore has no egui or crate dependencies.
//!
//! Offsets count Rust `char`s, not bytes, matching `history::Caret`,
//! `selections` and egui's cursor coordinates. A byte offset would disagree
//! with the editor's columns as soon as the document contains a non-ASCII
//! character, and every navigation helper in the project already counts chars.

/// One caret. `offset` is the moving end, `anchor` the fixed end.
///
/// `offset == anchor` is a plain caret; otherwise the pair is a selection.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Caret {
    pub offset: usize,
    pub anchor: usize,
}

impl Caret {
    /// Selection range as `(start, end)`, independent of direction.
    fn range(self) -> (usize, usize) {
        if self.anchor <= self.offset {
            (self.anchor, self.offset)
        } else {
            (self.offset, self.anchor)
        }
    }

    fn collapsed(offset: usize) -> Self {
        Self {
            offset,
            anchor: offset,
        }
    }
}

/// Sort by selection start, drop duplicates and merge overlapping ranges.
///
/// Merged carets come out as forward selections (`anchor <= offset`): keeping
/// the direction of whichever caret happened to be first would make the result
/// depend on insertion order. Adjacent ranges stay separate because they do
/// not overlap, and typing into both is well defined.
fn normalize(mut carets: Vec<Caret>) -> Vec<Caret> {
    carets.sort_by_key(|caret| caret.range());
    let mut merged: Vec<Caret> = Vec::with_capacity(carets.len());
    for caret in carets {
        let (start, end) = caret.range();
        match merged.last_mut() {
            Some(last) => {
                let (last_start, last_end) = last.range();
                if start < last_end {
                    // One selection can hold at most one caret, so keep the
                    // union instead of typing the same text twice.
                    *last = Caret {
                        offset: end.max(last_end),
                        anchor: last_start,
                    };
                } else if start == last_start && end == last_end {
                    // Two collapsed carets at the same spot: the overlap test
                    // above cannot see them because their range is empty.
                    continue;
                } else {
                    merged.push(caret);
                }
            }
            None => merged.push(caret),
        }
    }
    merged
}

/// Add one caret, returning the sorted, de-duplicated and merged set.
pub fn add(carets: &[Caret], caret: Caret) -> Vec<Caret> {
    let mut all = carets.to_vec();
    all.push(caret);
    normalize(all)
}

/// Remove the caret at `index` in the normalized order.
///
/// An index past the end leaves the set unchanged, so a stale index from the
/// GUI cannot panic the editor.
pub fn remove(carets: &[Caret], index: usize) -> Vec<Caret> {
    let mut remaining = carets.to_vec();
    if index < remaining.len() {
        remaining.remove(index);
    }
    remaining
}

/// Type `typed` at every caret and return the new text plus updated carets.
///
/// Each caret replaces its selection, or inserts at a plain caret. Overlapping
/// carets are merged first so the same text is not typed twice. The edits are
/// applied from the end of the document towards the start, which keeps every
/// byte offset still to be handled valid.
pub fn type_at(text: &str, carets: &[Caret], typed: &str) -> (String, Vec<Caret>) {
    // Clamp before normalizing: two carets far past the end collapse onto the
    // same final offset and must merge there, not stay as duplicates.
    let limit = text.chars().count();
    let clamped: Vec<Caret> = carets
        .iter()
        .map(|caret| {
            let (start, end) = caret.range();
            Caret {
                anchor: start.min(limit),
                offset: end.min(limit),
            }
        })
        .collect();
    let ordered = normalize(clamped);
    if ordered.is_empty() {
        return (text.to_string(), Vec::new());
    }

    // Char offset -> byte offset. Slicing a &str needs byte indices while the
    // editor counts characters.
    let mut bytes: Vec<usize> = text.char_indices().map(|(byte, _)| byte).collect();
    bytes.push(text.len());

    let mut edited = text.to_string();
    for caret in ordered.iter().rev() {
        let (start, end) = caret.range();
        edited.replace_range(bytes[start]..bytes[end], typed);
    }

    // Positions in the final text: an edit shifts every later caret by
    // `typed - replaced`, so carry that delta forward in document order.
    let typed_len = typed.chars().count();
    let mut updated = Vec::with_capacity(ordered.len());
    let mut delta: isize = 0;
    for caret in &ordered {
        let (start, end) = caret.range();
        let position = start as isize + typed_len as isize + delta;
        updated.push(Caret::collapsed(position as usize));
        delta += typed_len as isize - (end - start) as isize;
    }
    (edited, updated)
}

/// Char offset where each line begins, `starts[0]` always 0.
///
/// A trailing newline opens an empty final line: a caret can sit there, and it
/// must be addressable by `add_above`. In CRLF text the `\r` belongs to the
/// line it terminates; only `\n` starts the next one.
pub fn line_starts(text: &str) -> Vec<usize> {
    let mut starts = vec![0];
    for (index, ch) in text.chars().enumerate() {
        if ch == '\n' {
            starts.push(index + 1);
        }
    }
    starts
}

/// Line index containing `offset`, clamped to the last line.
fn line_of(starts: &[usize], offset: usize) -> usize {
    starts
        .partition_point(|start| *start <= offset)
        .saturating_sub(1)
}

/// Char offset just past the last content char of `line`, excluding its
/// terminator, so a caret never lands between `\r` and `\n` or after the `\n`.
fn line_end(chars: &[char], starts: &[usize], line: usize) -> usize {
    let mut end = if line + 1 < starts.len() {
        starts[line + 1]
    } else {
        chars.len()
    };
    while end > starts[line] && matches!(chars[end - 1], '\n' | '\r') {
        end -= 1;
    }
    end
}

/// Shared implementation of `add_above` (`step == -1`) and `add_below`.
fn add_on_line(text: &str, carets: &[Caret], step: isize) -> Vec<Caret> {
    let starts = line_starts(text);
    let chars: Vec<char> = text.chars().collect();
    let mut all = carets.to_vec();
    for caret in carets {
        let line = line_of(&starts, caret.offset);
        let target = line as isize + step;
        if target < 0 || target as usize >= starts.len() {
            continue;
        }
        let target = target as usize;
        // Same visual column on the neighbouring line, clamped to that line's
        // content so a short line cannot push the caret past its newline.
        let column = caret.offset - starts[line];
        let end = line_end(&chars, &starts, target);
        all.push(Caret::collapsed((starts[target] + column).min(end)));
    }
    normalize(all)
}

/// Add a plain caret on the line above every caret, keeping the column.
pub fn add_above(text: &str, carets: &[Caret]) -> Vec<Caret> {
    add_on_line(text, carets, -1)
}

/// Add a plain caret on the line below every caret, keeping the column.
pub fn add_below(text: &str, carets: &[Caret]) -> Vec<Caret> {
    add_on_line(text, carets, 1)
}

/// One-line status such as `2 caret(s), 1 selection(s)`.
pub fn summary(carets: &[Caret]) -> String {
    let selections = carets
        .iter()
        .filter(|caret| caret.anchor != caret.offset)
        .count();
    format!("{} caret(s), {} selection(s)", carets.len(), selections)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn caret(offset: usize) -> Caret {
        Caret {
            offset,
            anchor: offset,
        }
    }

    fn selection(anchor: usize, offset: usize) -> Caret {
        Caret { offset, anchor }
    }

    #[test]
    fn add_sorts_and_dedups() {
        let carets = add(&[], caret(10));
        let carets = add(&carets, caret(2));
        let carets = add(&carets, caret(10));
        assert_eq!(carets, vec![caret(2), caret(10)]);
    }

    #[test]
    fn add_merges_overlapping_selections() {
        let carets = add(&[], selection(4, 1));
        let carets = add(&carets, selection(3, 6));
        assert_eq!(carets, vec![selection(1, 6)]);
    }

    #[test]
    fn add_merges_a_caret_inside_a_selection() {
        let carets = add(&[], selection(1, 6));
        let carets = add(&carets, caret(3));
        assert_eq!(carets, vec![selection(1, 6)]);
    }

    #[test]
    fn add_keeps_touching_selections_separate() {
        let carets = add(&[], selection(0, 2));
        let carets = add(&carets, selection(2, 4));
        assert_eq!(carets, vec![selection(0, 2), selection(2, 4)]);
    }

    #[test]
    fn remove_drops_one_index_and_ignores_past_end() {
        let carets = vec![caret(1), caret(4), caret(9)];
        assert_eq!(remove(&carets, 1), vec![caret(1), caret(9)]);
        assert_eq!(remove(&carets, 9), carets);
    }

    #[test]
    fn type_at_inserts_at_every_caret() {
        let carets = vec![caret(0), caret(3)];
        let (text, updated) = type_at("abc", &carets, "X");
        assert_eq!(text, "XabcX");
        assert_eq!(updated, vec![caret(1), caret(5)]);
    }

    #[test]
    fn type_at_replaces_each_selection() {
        let carets = vec![selection(0, 2), selection(4, 6)];
        let (text, updated) = type_at("abcdef", &carets, "-");
        assert_eq!(text, "-cd-");
        assert_eq!(updated, vec![caret(1), caret(4)]);
    }

    #[test]
    fn type_at_counts_characters_not_bytes() {
        // "é" is two bytes but one character, so a caret after it is at 1.
        let (text, updated) = type_at("é!", &[caret(1)], "x");
        assert_eq!(text, "éx!");
        assert_eq!(updated, vec![caret(2)]);
    }

    #[test]
    fn type_at_merges_overlapping_carets_before_typing() {
        let carets = vec![selection(0, 4), caret(2)];
        let (text, updated) = type_at("abcd", &carets, "Z");
        assert_eq!(text, "Z");
        assert_eq!(updated, vec![caret(1)]);
    }

    #[test]
    fn type_at_clamps_offsets_past_the_end() {
        let (text, updated) = type_at("ab", &[caret(99)], "!");
        assert_eq!(text, "ab!");
        assert_eq!(updated, vec![caret(3)]);
    }

    #[test]
    fn type_at_without_carets_keeps_text() {
        let (text, updated) = type_at("ab", &[], "x");
        assert_eq!(text, "ab");
        assert!(updated.is_empty());
    }

    #[test]
    fn line_starts_counts_characters_and_keeps_trailing_line() {
        assert_eq!(line_starts(""), vec![0]);
        assert_eq!(line_starts("a\nb"), vec![0, 2]);
        assert_eq!(line_starts("a\n"), vec![0, 2]);
        // CRLF: only \n opens the next line.
        assert_eq!(line_starts("a\r\nb"), vec![0, 3]);
        // Two bytes, one char: the second line starts at char 2, not byte 3.
        assert_eq!(line_starts("é\nx"), vec![0, 2]);
    }

    #[test]
    fn add_above_and_below_keep_the_column() {
        let text = "one\ntwo\nthree";
        // Caret on the "w" of "two" (line 1, column 1).
        let carets = vec![caret(5)];
        assert_eq!(add_above(text, &carets), vec![caret(1), caret(5)]);
        assert_eq!(add_below(text, &carets), vec![caret(5), caret(9)]);
    }

    #[test]
    fn add_above_clamps_to_a_shorter_line() {
        let text = "a\nlong";
        // Line 1, column 4; the line above has only one char.
        let carets = vec![caret(6)];
        assert_eq!(add_above(text, &carets), vec![caret(1), caret(6)]);
    }

    #[test]
    fn add_above_at_first_line_and_below_at_last_line_add_nothing() {
        let text = "a\nb";
        assert_eq!(add_above(text, &[caret(0)]), vec![caret(0)]);
        assert_eq!(add_below(text, &[caret(2)]), vec![caret(2)]);
    }

    #[test]
    fn add_above_ignores_crlf_terminators() {
        let text = "ab\r\ncd";
        // Caret at the end of "cd": line 1, column 2.
        let carets = vec![caret(6)];
        // Line 0 content ends at 2, before \r\n.
        assert_eq!(add_above(text, &carets), vec![caret(2), caret(6)]);
    }

    #[test]
    fn summary_counts_selections() {
        assert_eq!(summary(&[]), "0 caret(s), 0 selection(s)");
        assert_eq!(
            summary(&[caret(1), selection(3, 5)]),
            "2 caret(s), 1 selection(s)"
        );
    }
}
