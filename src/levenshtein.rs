//! Levenshtein edit distance and did-you-mean suggestions.
//!
//! Go to File and rename use this to offer near matches when an exact name is
//! not found. The distance is char based, so a multi-byte character counts as
//! one edit, and the dynamic-programming table keeps only two rows: memory is
//! O(min(a, b)) because these helpers run on every keystroke over long file
//! lists.

/// Edit distance between `a` and `b`, counted in characters.
///
/// Insertions, deletions and substitutions each cost one. Two rows of the
/// table are enough for the final value, and the row is kept on the shorter
/// string so memory follows the shorter input.
pub fn distance(a: &str, b: &str) -> usize {
    // Collect up front: the inner loop needs O(1) indexing, and byte indices
    // would split multi-byte characters.
    let a_chars: Vec<char> = a.chars().collect();
    let b_chars: Vec<char> = b.chars().collect();

    // The distance is symmetric, so swapping costs nothing and bounds both
    // rows by the shorter input.
    let (short, long) = if a_chars.len() <= b_chars.len() {
        (a_chars.as_slice(), b_chars.as_slice())
    } else {
        (b_chars.as_slice(), a_chars.as_slice())
    };

    let mut previous: Vec<usize> = (0..=short.len()).collect();
    let mut current = vec![0usize; short.len() + 1];

    for (row, &long_char) in long.iter().enumerate() {
        // Empty prefix of `long` against the growing `short` prefix.
        current[0] = row + 1;
        for (column, &short_char) in short.iter().enumerate() {
            let substitution = previous[column] + (short_char != long_char) as usize;
            let insertion = previous[column + 1] + 1;
            let deletion = current[column] + 1;
            current[column + 1] = substitution.min(insertion).min(deletion);
        }
        std::mem::swap(&mut previous, &mut current);
    }

    previous[short.len()]
}

/// Similarity in `0.0..=1.0`: one minus the distance divided by the longer
/// character length.
///
/// Two empty strings are identical, so they score `1.0` instead of dividing
/// by zero.
pub fn similarity(a: &str, b: &str) -> f32 {
    let longest = a.chars().count().max(b.chars().count());
    if longest == 0 {
        return 1.0;
    }
    1.0 - distance(a, b) as f32 / longest as f32
}

/// Candidate nearest to `query`, with its distance.
///
/// Ties keep the first candidate in the given order, which lets callers rank
/// candidates by their own ordering (for example recency) before calling this.
pub fn closest<'a>(query: &str, candidates: &'a [String]) -> Option<(&'a str, usize)> {
    let mut best: Option<(&'a str, usize)> = None;
    for candidate in candidates {
        let candidate_distance = distance(query, candidate);
        // Strictly smaller only: equal distances keep the earlier candidate.
        let improves = match best {
            Some((_, best_distance)) => candidate_distance < best_distance,
            None => true,
        };
        if improves {
            best = Some((candidate.as_str(), candidate_distance));
        }
    }
    best
}

/// Candidates within `max_distance` of `query`, nearest first.
///
/// Results are ordered by distance and then by name so the list is stable
/// regardless of the order candidates were collected in.
pub fn suggested<'a>(
    query: &str,
    candidates: &'a [String],
    max_distance: usize,
) -> Vec<(&'a str, usize)> {
    let mut matches: Vec<(&'a str, usize)> = candidates
        .iter()
        .map(|candidate| (candidate.as_str(), distance(query, candidate)))
        .filter(|(_, candidate_distance)| *candidate_distance <= max_distance)
        .collect();
    matches.sort_by(|left, right| left.1.cmp(&right.1).then_with(|| left.0.cmp(right.0)));
    matches
}

#[cfg(test)]
mod tests {
    use super::*;

    fn owned(names: &[&str]) -> Vec<String> {
        names.iter().map(|name| name.to_string()).collect()
    }

    #[test]
    fn classic_example() {
        assert_eq!(distance("kitten", "sitting"), 3);
        assert_eq!(distance("sitting", "kitten"), 3);
    }

    #[test]
    fn empty_inputs() {
        assert_eq!(distance("", ""), 0);
        assert_eq!(distance("", "abc"), 3);
        assert_eq!(distance("abc", ""), 3);
        assert_eq!(similarity("", ""), 1.0);
        assert_eq!(closest("abc", &[]), None);
    }

    #[test]
    fn unicode_counts_characters() {
        // `é` is one char even though it is two UTF-8 bytes.
        assert_eq!("é".chars().count(), 1);
        assert_eq!(distance("é", "e"), 1);
        assert_eq!(distance("café", "cafe"), 1);
        assert_eq!(distance("日本語", "日本"), 1);
    }

    #[test]
    fn similarity_stays_in_bounds() {
        for (a, b) in [
            ("kitten", "sitting"),
            ("", "abc"),
            ("abc", ""),
            ("日本語", "日本"),
        ] {
            let value = similarity(a, b);
            assert!((0.0..=1.0).contains(&value), "{a} vs {b} gave {value}");
        }
        assert_eq!(similarity("abc", "abc"), 1.0);
        assert_eq!(similarity("abc", ""), 0.0);
    }

    #[test]
    fn closest_keeps_first_on_ties() {
        // Both are one substitution away from `aa`.
        let candidates = owned(&["ab", "ba"]);
        assert_eq!(closest("aa", &candidates), Some(("ab", 1)));
    }

    #[test]
    fn closest_picks_the_nearest() {
        let candidates = owned(&["kitten", "sitting", "mitten"]);
        assert_eq!(closest("sittin", &candidates), Some(("sitting", 1)));
    }

    #[test]
    fn suggested_filters_and_orders() {
        let candidates = owned(&["cut", "dog", "cat", "cast", "cot"]);
        // The distance-1 group is ordered by name, not by input order.
        assert_eq!(
            suggested("cat", &candidates, 1),
            vec![("cat", 0), ("cast", 1), ("cot", 1), ("cut", 1)]
        );
        assert_eq!(suggested("cat", &candidates, 0), vec![("cat", 0)]);
        assert!(suggested("cat", &candidates, 0)
            .iter()
            .all(|(_, candidate_distance)| *candidate_distance == 0));
    }
}
