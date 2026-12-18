//! Fuzzy matching for an Android Studio-style "Go to File" dialog.
//!
//! The query is a subsequence: every query character must appear in order in
//! the candidate, but not necessarily next to each other. The best alignment
//! is scored and ranked:
//!
//! - `+10` for every matched query character;
//! - `+12` for each match directly after the previous one;
//! - `+10` when the match starts a word (start of text, after `/ \ _ - .` or a
//!   space, or at a lowercase-to-uppercase transition);
//! - `+2` when the candidate character has the query's exact case;
//! - `-2` for every candidate character skipped between two matches.
//!
//! Case-insensitive comparison uses Unicode lowercase mappings. Scores are
//! relative: they are only meaningful when comparing candidates for the same
//! query.

/// Base score for every query character that is matched.
const MATCH_SCORE: i64 = 10;
/// Extra score when a match is adjacent to the previous match.
const CONSECUTIVE_BONUS: i64 = 12;
/// Extra score when a match begins a word or path component.
const BOUNDARY_BONUS: i64 = 10;
/// Extra score when the candidate character has the query's exact case.
const EXACT_CASE_BONUS: i64 = 2;
/// Cost of each skipped candidate character between two matches.
const GAP_PENALTY: i64 = 2;

/// Score how well `query` matches `candidate`.
///
/// Returns `None` when `query` is not a subsequence of `candidate` (matching is
/// case-insensitive). An empty query matches every candidate with score `0`.
/// Higher scores are better; the module documentation lists the weights.
pub fn score(candidate: &str, query: &str) -> Option<i32> {
    if query.is_empty() {
        return Some(0);
    }

    let candidate_chars: Vec<char> = candidate.chars().collect();
    let query_chars: Vec<char> = query.chars().collect();
    if query_chars.len() > candidate_chars.len() {
        return None;
    }

    // `previous[i]` is the best score for the query prefix processed so far
    // when its last character is matched exactly at candidate index `i`.
    let mut previous: Vec<Option<i64>> = vec![None; candidate_chars.len()];
    for (index, &candidate_char) in candidate_chars.iter().enumerate() {
        if chars_equal_fold(candidate_char, query_chars[0]) {
            previous[index] = Some(match_points(&candidate_chars, index, query_chars[0]));
        }
    }

    for &query_char in query_chars.iter().skip(1) {
        let mut current: Vec<Option<i64>> = vec![None; candidate_chars.len()];
        // For a non-adjacent previous match at `k`, the gap cost is
        // `-GAP_PENALTY * (index - k - 1)`. Keeping the maximum of
        // `previous[k] + GAP_PENALTY * k` for `k <= index - 2` makes each row
        // linear instead of scanning every earlier match.
        let mut best_prefix: Option<i64> = None;

        for index in 0..candidate_chars.len() {
            if index >= 2 {
                if let Some(value) = previous[index - 2] {
                    let weighted =
                        value.saturating_add(GAP_PENALTY.saturating_mul(index_as_i64(index - 2)));
                    best_prefix = Some(match best_prefix {
                        Some(best) => best.max(weighted),
                        None => weighted,
                    });
                }
            }

            if !chars_equal_fold(candidate_chars[index], query_char) {
                continue;
            }

            let mut best_previous: Option<i64> = None;
            if index > 0 {
                if let Some(value) = previous[index - 1] {
                    best_previous = Some(value.saturating_add(CONSECUTIVE_BONUS));
                }
            }
            if let Some(prefix) = best_prefix {
                let scattered = prefix
                    .saturating_add(GAP_PENALTY)
                    .saturating_sub(GAP_PENALTY.saturating_mul(index_as_i64(index)));
                best_previous = Some(match best_previous {
                    Some(best) => best.max(scattered),
                    None => scattered,
                });
            }

            if let Some(value) = best_previous {
                current[index] =
                    Some(value.saturating_add(match_points(&candidate_chars, index, query_char)));
            }
        }

        previous = current;
    }

    previous.into_iter().flatten().max().map(to_bounded_i32)
}

/// Rank `candidates` against `query`.
///
/// Each result is `(original_index, score)`, sorted by score descending and
/// then by index ascending. Candidates that do not match are omitted. An empty
/// query returns every candidate with score `0`, in index order.
pub fn matches(candidates: &[String], query: &str) -> Vec<(usize, i32)> {
    let mut ranked: Vec<(usize, i32)> = candidates
        .iter()
        .enumerate()
        .filter_map(|(index, candidate)| score(candidate, query).map(|value| (index, value)))
        .collect();
    ranked.sort_by(|left, right| right.1.cmp(&left.1).then_with(|| left.0.cmp(&right.0)));
    ranked
}

/// Score one matched character at `index`.
fn match_points(candidate: &[char], index: usize, query: char) -> i64 {
    let mut points = MATCH_SCORE;
    if is_word_start(candidate, index) {
        points += BOUNDARY_BONUS;
    }
    if candidate.get(index).copied() == Some(query) {
        points += EXACT_CASE_BONUS;
    }
    points
}

/// Whether the character at `index` begins a word or path component.
fn is_word_start(chars: &[char], index: usize) -> bool {
    if index == 0 {
        return true;
    }
    let Some(&current) = chars.get(index) else {
        return false;
    };
    let Some(&previous) = chars.get(index - 1) else {
        return false;
    };
    is_separator(previous) || (previous.is_lowercase() && current.is_uppercase())
}

/// Characters that separate path components or words.
fn is_separator(character: char) -> bool {
    matches!(character, '/' | '\\' | '_' | '-' | '.' | ' ')
}

/// Case-insensitive equality for one character pair.
fn chars_equal_fold(left: char, right: char) -> bool {
    if left == right {
        return true;
    }
    // A user typing a Windows path and a tree entry stored with `/` (or the
    // reverse) mean the same directory separator.
    if matches!(left, '/' | '\\') && matches!(right, '/' | '\\') {
        return true;
    }
    if left.is_ascii() && right.is_ascii() {
        return left.eq_ignore_ascii_case(&right);
    }
    left.to_lowercase().eq(right.to_lowercase())
}

/// Convert an index without ever panicking on an exotic platform width.
fn index_as_i64(index: usize) -> i64 {
    i64::try_from(index).unwrap_or(i64::MAX)
}

/// Keep an accumulated score inside the public `i32` range.
fn to_bounded_i32(value: i64) -> i32 {
    value.clamp(i32::MIN as i64, i32::MAX as i64) as i32
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn subsequence_hits_and_misses() {
        assert!(score("MainActivity.kt", "mav").is_some());
        assert!(score("MainActivity.kt", "main").is_some());
        assert_eq!(score("MainActivity.kt", "mavz"), None);
        assert_eq!(score("abc", "acb"), None);
        assert_eq!(score("", "x"), None);
    }

    #[test]
    fn matching_is_case_insensitive_but_exact_case_scores_higher() {
        let candidate = "MainActivity.kt";
        assert!(score(candidate, "main").is_some());
        assert!(score(candidate, "MAIN").is_some());
        assert!(score(candidate, "Main") > score(candidate, "main"));
    }

    #[test]
    fn consecutive_matches_beat_scattered_ones() {
        assert!(score("abcdef", "abc") > score("axbxcx", "abc"));
        assert!(score("abcdef", "abc") > score("a_b_c", "abc"));
    }

    #[test]
    fn word_boundaries_add_score() {
        assert!(score("foo_bar", "fb") > score("foobar", "fb"));
        assert!(score("MainActivity.kt", "mav") > score("xmxxaxxv", "mav"));
    }

    #[test]
    fn matches_are_ordered_by_score_then_index() {
        let candidates = vec!["axbxcx".to_string(), "abc".to_string(), "zzz".to_string()];
        let ranked = matches(&candidates, "abc");
        assert_eq!(
            ranked.iter().map(|(index, _)| *index).collect::<Vec<_>>(),
            vec![1, 0]
        );
        assert!(ranked[0].1 > ranked[1].1);

        let tied = matches(&["ab".to_string(), "ab".to_string()], "a");
        assert_eq!(tied.len(), 2);
        assert_eq!(tied[0], (0, tied[0].1));
        assert_eq!(tied[1], (1, tied[1].1));
        assert_eq!(tied[0].1, tied[1].1);
    }

    #[test]
    fn empty_query_returns_every_candidate_with_zero() {
        assert_eq!(score("anything", ""), Some(0));
        assert_eq!(score("", ""), Some(0));
        let candidates = vec!["beta".to_string(), "alpha".to_string()];
        assert_eq!(matches(&candidates, ""), vec![(0, 0), (1, 0)]);
        assert!(matches(&[], "").is_empty());
    }

    #[test]
    fn unicode_is_matched_as_characters() {
        assert!(score("café/MainActivity.kt", "café").is_some());
        assert!(score("café/MainActivity.kt", "CAFÉ").is_some());
        assert!(score("日本語ファイル.kt", "日本語").is_some());
        assert!(score("日本語ファイル.kt", "語フ").is_some());
        assert_eq!(score("日本語ファイル.kt", "語日"), None);
        assert!(score("Éclair.kt", "éc").is_some());
    }

    /// RS-049: Go to File feeds the whole relative path, so a query may name
    /// a directory, a file, or both.
    #[test]
    fn path_queries_match_directories_and_file_names() {
        assert!(score("src/ui/MainActivity.kt", "ui").is_some());
        assert!(score("src/ui/MainActivity.kt", "ui/main").is_some());
        // Windows separators reach the matcher unchanged from the tree.
        assert!(score(r"src\ui\MainActivity.kt", "ui/main").is_some());
        // ...and a user typing a Windows separator still matches a `/` path.
        assert!(score("src/ui/MainActivity.kt", r"ui\main").is_some());
        assert!(score("src/ui/MainActivity.kt", "srcmain").is_some());
        // The file name alone still matches from any directory...
        assert!(score("test/ui/MainActivity.kt", "main").is_some());
        // ...while a directory that is not on the path does not.
        assert_eq!(score("src/ui/MainActivity.kt", "network/main"), None);
    }
}
