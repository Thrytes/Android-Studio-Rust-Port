//! Case-preserving whole-word replacement.
//!
//! Replace-all normally uses one spelling, but source text can contain `foo`,
//! `Foo`, and `FOO`. Each hit is classified before the replacement is written so
//! the replacement keeps the capitalization of the occurrence it replaces.

/// True for characters that can be part of a word or identifier.
fn is_word_char(c: char) -> bool {
    c.is_alphanumeric() || c == '_'
}

/// Classify capitalization: `"upper"`, `"lower"`, `"capitalized"`, `"mixed"`,
/// or `"empty"`.
///
/// Only cased letters are considered; punctuation and digits do not change the
/// style. A non-empty word without cased letters has no pattern to preserve, so
/// it is reported as mixed.
pub fn detect(word: &str) -> &'static str {
    if word.is_empty() {
        return "empty";
    }

    let letters: Vec<char> = word
        .chars()
        .filter(|c| c.is_uppercase() || c.is_lowercase())
        .collect();
    if letters.is_empty() {
        return "mixed";
    }

    if letters.iter().all(|c| c.is_uppercase()) {
        "upper"
    } else if letters.iter().all(|c| c.is_lowercase()) {
        "lower"
    } else if letters[0].is_uppercase() && letters[1..].iter().all(|c| c.is_lowercase()) {
        "capitalized"
    } else {
        "mixed"
    }
}

/// Rewrite `replacement` in the named style.
///
/// `mixed` means "leave it alone": there is no single pattern to impose, and
/// the replacement already carries the author's chosen spelling. Unknown styles
/// are treated the same way.
pub fn apply_case(replacement: &str, style: &str) -> String {
    match style {
        "upper" => replacement.to_uppercase(),
        "lower" => replacement.to_lowercase(),
        "capitalized" => capitalize(replacement),
        _ => replacement.to_string(),
    }
}

/// Uppercase the first character and lowercase the remainder.
fn capitalize(word: &str) -> String {
    let mut chars = word.chars();
    match chars.next() {
        Some(first) => first
            .to_uppercase()
            .chain(chars.as_str().to_lowercase().chars())
            .collect(),
        None => String::new(),
    }
}

/// Replace whole-word, case-insensitive occurrences of `word`.
///
/// Every occurrence is replaced separately with its own detected style applied
/// to `replacement`. The returned pairs are `(found, replaced)` in text order.
/// An empty `word` matches nothing: otherwise it would match between every pair
/// of characters and could not be a whole word.
pub fn replace_preserving(
    text: &str,
    word: &str,
    replacement: &str,
) -> (String, Vec<(String, String)>) {
    if word.is_empty() {
        return (text.to_string(), Vec::new());
    }

    let text_chars: Vec<char> = text.chars().collect();
    let word_chars: Vec<char> = word.chars().collect();
    let mut ranges = Vec::new();
    let mut start = 0;
    while start + word_chars.len() <= text_chars.len() {
        let end = start + word_chars.len();
        if equal_ignore_case(&text_chars[start..end], &word_chars)
            && is_whole_word(&text_chars, start, end)
        {
            ranges.push((start, end));
            // Accepted hits do not overlap, so resume after this one.
            start = end;
        } else {
            // A rejected candidate can still contain the start of a valid hit.
            start += 1;
        }
    }

    if ranges.is_empty() {
        return (text.to_string(), Vec::new());
    }

    // Character ranges become byte ranges once, at the edges, so the original
    // text can be copied verbatim between replacements (including non-ASCII).
    let byte_offsets: Vec<usize> = text
        .char_indices()
        .map(|(byte, _)| byte)
        .chain(std::iter::once(text.len()))
        .collect();
    let mut output = String::with_capacity(text.len());
    let mut pairs = Vec::with_capacity(ranges.len());
    let mut copied_to = 0;
    for (start, end) in ranges {
        let start_byte = byte_offsets[start];
        let end_byte = byte_offsets[end];
        output.push_str(&text[copied_to..start_byte]);
        let found = text[start_byte..end_byte].to_string();
        let replaced = apply_case(replacement, detect(&found));
        output.push_str(&replaced);
        pairs.push((found, replaced));
        copied_to = end_byte;
    }
    output.push_str(&text[copied_to..]);

    (output, pairs)
}

/// Compare equal-length slices without regard to case.
///
/// Each character is compared by its lowercase form, which handles non-ASCII
/// letters without changing the original character offsets.
fn equal_ignore_case(left: &[char], right: &[char]) -> bool {
    left.len() == right.len()
        && left
            .iter()
            .zip(right)
            .all(|(&a, &b)| a == b || a.to_lowercase().eq(b.to_lowercase()))
}

/// Both neighbouring characters must be non-word characters (or absent).
fn is_whole_word(chars: &[char], start: usize, end: usize) -> bool {
    let before = start.checked_sub(1).and_then(|index| chars.get(index));
    let after = chars.get(end);
    !before.is_some_and(|&c| is_word_char(c)) && !after.is_some_and(|&c| is_word_char(c))
}

/// Render replacement pairs as `foo -> bar, Foo -> Bar`.
pub fn summary(replaced: &[(String, String)]) -> String {
    replaced
        .iter()
        .map(|(found, replacement)| format!("{found} -> {replacement}"))
        .collect::<Vec<_>>()
        .join(", ")
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn detects_each_case_style_and_empty() {
        assert_eq!(detect(""), "empty");
        assert_eq!(detect("hello"), "lower");
        assert_eq!(detect("Hello"), "capitalized");
        assert_eq!(detect("HELLO"), "upper");
        assert_eq!(detect("hELLo"), "mixed");
    }

    #[test]
    fn applies_each_case_style() {
        assert_eq!(apply_case("hello", "upper"), "HELLO");
        assert_eq!(apply_case("HELLO", "lower"), "hello");
        assert_eq!(apply_case("hello", "capitalized"), "Hello");
        assert_eq!(apply_case("hELLo", "mixed"), "hELLo");
    }

    #[test]
    fn replaces_three_case_variants() {
        let (text, pairs) = replace_preserving("foo Foo FOO", "foo", "bar");
        assert_eq!(text, "bar Bar BAR");
        assert_eq!(
            pairs,
            vec![
                ("foo".to_string(), "bar".to_string()),
                ("Foo".to_string(), "Bar".to_string()),
                ("FOO".to_string(), "BAR".to_string()),
            ]
        );
    }

    #[test]
    fn mixed_occurrence_keeps_replacement_as_written() {
        let (text, pairs) = replace_preserving("fOo", "foo", "bAr");
        assert_eq!(text, "bAr");
        assert_eq!(pairs, vec![("fOo".to_string(), "bAr".to_string())]);
    }

    #[test]
    fn no_match_returns_text_and_empty_pairs() {
        let (text, pairs) = replace_preserving("food foo_bar", "foo", "bar");
        assert_eq!(text, "food foo_bar");
        assert!(pairs.is_empty());
    }

    #[test]
    fn summary_lists_pairs_in_order() {
        let pairs = vec![
            ("foo".to_string(), "bar".to_string()),
            ("Foo".to_string(), "Bar".to_string()),
            ("FOO".to_string(), "BAR".to_string()),
        ];
        assert_eq!(summary(&pairs), "foo -> bar, Foo -> Bar, FOO -> BAR");
    }

    #[test]
    fn empty_text_has_no_matches() {
        let (text, pairs) = replace_preserving("", "foo", "bar");
        assert_eq!(text, "");
        assert!(pairs.is_empty());
    }
}
