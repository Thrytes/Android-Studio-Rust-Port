//! Exclude individual matches from a Replace All operation.
//!
//! The find-and-replace bar lists every occurrence of the search word and lets
//! the user uncheck one before pressing Replace All. This module owns that
//! model: find whole-word matches, toggle their `included` flag, and apply only
//! the included ones. Offsets are character offsets so a match list stays
//! valid for text containing non-ASCII characters.

/// One occurrence of the searched word.
///
/// `start`/`end` are character offsets into the source text; `end` is
/// exclusive. `included` is the checkbox state shown in the UI.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Match {
    pub start: usize,
    pub end: usize,
    pub included: bool,
}

/// Find whole-word, non-overlapping occurrences of `word` in `source`.
///
/// Results are sorted by position and start out included. An empty word has no
/// matches, and a match that is part of a longer word is skipped.
pub fn parse(source: &str, word: &str) -> Vec<Match> {
    let source_chars: Vec<char> = source.chars().collect();
    let word_chars: Vec<char> = word.chars().collect();
    let mut matches = Vec::new();
    if word_chars.is_empty() {
        return matches;
    }

    let mut cursor = 0;
    while cursor + word_chars.len() <= source_chars.len() {
        if source_chars[cursor..cursor + word_chars.len()] == word_chars[..] {
            let before_ok = cursor == 0 || !is_word_char(source_chars[cursor - 1]);
            let end = cursor + word_chars.len();
            let after_ok = end == source_chars.len() || !is_word_char(source_chars[end]);
            if before_ok && after_ok {
                matches.push(Match {
                    start: cursor,
                    end,
                    included: true,
                });
                // Consume the match so the next search cannot overlap it.
                cursor = end;
                continue;
            }
        }
        cursor += 1;
    }
    matches
}

/// Return a copy of `matches` with `included` flipped at `index`.
///
/// An out-of-range index leaves the list unchanged; the caller keeps its old
/// list either way, which makes this safe to use from a click handler.
pub fn toggle(matches: &[Match], index: usize) -> Vec<Match> {
    let mut toggled = matches.to_vec();
    if let Some(item) = toggled.get_mut(index) {
        item.included = !item.included;
    }
    toggled
}

/// Number of matches that Replace All will actually replace.
pub fn included_count(matches: &[Match]) -> usize {
    matches.iter().filter(|item| item.included).count()
}

/// Replace every included match in `text`.
///
/// Returns the new text and how many spans were replaced. Excluded matches are
/// left untouched. Spans are applied from the end so character offsets of
/// earlier matches stay valid while the string changes length.
pub fn replace_all(text: &str, matches: &[Match], replacement: &str) -> (String, usize) {
    let boundaries = char_boundaries(text);
    let mut result = text.to_string();
    let mut count = 0;

    let mut ordered: Vec<&Match> = matches.iter().filter(|item| item.included).collect();
    ordered.sort_by_key(|a| std::cmp::Reverse(a.start));

    // Start of the last replaced span: an earlier match must end at or before
    // it, otherwise the two spans overlap.
    let mut boundary = text.len();
    for item in ordered {
        let (Some(&start), Some(&end)) = (boundaries.get(item.start), boundaries.get(item.end))
        else {
            continue;
        };
        // Ignore malformed spans instead of panicking on a bad match list.
        if start > end || end > boundary {
            continue;
        }
        result.replace_range(start..end, replacement);
        boundary = start;
        count += 1;
    }
    (result, count)
}

/// Short label for the match list header, for example `3 match(es), 2 included`.
pub fn summary(matches: &[Match]) -> String {
    format!(
        "{} match(es), {} included",
        matches.len(),
        included_count(matches)
    )
}

/// Byte offset of each character boundary, plus the end of the text.
///
/// `str::replace_range` needs byte offsets, while the match list stores
/// character offsets.
fn char_boundaries(text: &str) -> Vec<usize> {
    text.char_indices()
        .map(|(byte, _)| byte)
        .chain(std::iter::once(text.len()))
        .collect()
}

/// Whether a character counts as part of a word for whole-word matching.
fn is_word_char(character: char) -> bool {
    character.is_alphanumeric() || character == '_'
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn parse_finds_two_whole_word_matches() {
        let matches = parse("cat scatter cat", "cat");
        assert_eq!(matches.len(), 2);
        assert_eq!((matches[0].start, matches[0].end), (0, 3));
        assert_eq!((matches[1].start, matches[1].end), (12, 15));
        assert!(matches.iter().all(|item| item.included));
    }

    #[test]
    fn toggle_off_and_on() {
        let matches = parse("foo foo", "foo");
        let off = toggle(&matches, 0);
        assert!(!off[0].included);
        assert!(off[1].included);

        let on = toggle(&off, 0);
        assert!(on[0].included);
        // The input list is not mutated.
        assert!(matches[0].included);
    }

    #[test]
    fn toggle_out_of_range_is_unchanged() {
        let matches = parse("foo foo", "foo");
        assert_eq!(toggle(&matches, 99), matches);
    }

    #[test]
    fn included_count_tracks_toggles() {
        let matches = parse("a a a", "a");
        assert_eq!(included_count(&matches), 3);
        assert_eq!(included_count(&toggle(&matches, 1)), 2);
    }

    #[test]
    fn replace_all_skips_excluded() {
        let matches = parse("foo bar foo", "foo");
        let excluded = toggle(&matches, 1);
        let (text, _) = replace_all("foo bar foo", &excluded, "baz");
        assert_eq!(text, "baz bar foo");
    }

    #[test]
    fn replace_all_reports_count() {
        let matches = parse("foo foo", "foo");
        let (text, count) = replace_all("foo foo", &matches, "x");
        assert_eq!(text, "x x");
        assert_eq!(count, 2);
    }

    #[test]
    fn replace_all_with_no_matches_leaves_text() {
        let (text, count) = replace_all("hello", &[], "x");
        assert_eq!(text, "hello");
        assert_eq!(count, 0);
    }

    #[test]
    fn summary_shows_total_and_included() {
        let matches = parse("a a a", "a");
        assert_eq!(summary(&matches), "3 match(es), 3 included");
        assert_eq!(summary(&toggle(&matches, 1)), "3 match(es), 2 included");
    }

    #[test]
    fn overlapping_input_does_not_overlap_matches() {
        // The second "a.a" starts inside the first one and is skipped.
        let matches = parse("a.a.a", "a.a");
        assert_eq!(matches.len(), 1);
        assert_eq!((matches[0].start, matches[0].end), (0, 3));
    }

    #[test]
    fn offsets_are_character_offsets() {
        let matches = parse("é foo", "foo");
        assert_eq!((matches[0].start, matches[0].end), (2, 5));
        let (text, count) = replace_all("é foo", &matches, "bar");
        assert_eq!(text, "é bar");
        assert_eq!(count, 1);
    }
}
