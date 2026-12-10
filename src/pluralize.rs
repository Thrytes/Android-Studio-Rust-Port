//! English pluralization for the "1 match" / "2 matches" strings all over the IDE.
//!
//! Only the handful of rules a UI label needs live here: an explicit
//! singular/plural pair for irregular nouns, plus the automatic `s` / `ies` /
//! `es` endings. Anything fancier (uncountable nouns, "person" -> "people")
//! belongs in an explicit [`plural`] call, not in a heuristic.

/// Format `count` with an explicit singular/plural pair: `1 file` / `2 files`.
///
/// The caller supplies both forms, so irregular nouns stay correct:
/// `plural(2, "child", "children")`.
pub fn plural(count: usize, singular: &str, plural: &str) -> String {
    let word = if count == 1 { singular } else { plural };
    with_count(count, word)
}

/// Format `count` with an automatically pluralized noun: `1 match` / `2 matches`.
pub fn plural_auto(count: usize, singular: &str) -> String {
    with_count(count, &noun(count, singular))
}

/// The noun alone, pluralized when `count != 1`: `file` / `files`.
pub fn noun(count: usize, singular: &str) -> String {
    if count == 1 {
        singular.to_string()
    } else {
        english_plural(singular)
    }
}

/// Attach the count to the noun; an empty noun leaves just the number, never
/// a dangling space.
fn with_count(count: usize, word: &str) -> String {
    if word.is_empty() {
        count.to_string()
    } else {
        format!("{count} {word}")
    }
}

/// Apply the common English plural rules to a regular noun.
fn english_plural(word: &str) -> String {
    // An empty noun has nothing to inflect; without this it would become "s".
    if word.is_empty() {
        return String::new();
    }
    // Consonant + y becomes ies (city -> cities); vowel + y just takes s
    // (day -> days), which is why the stem matters.
    if let Some(stem) = word.strip_suffix('y') {
        if ends_with_consonant(stem) {
            return format!("{stem}ies");
        }
    }
    // Sibilant endings take es so the plural stays pronounceable:
    // match -> matches, bus -> buses.
    if word.ends_with('s')
        || word.ends_with('x')
        || word.ends_with('z')
        || word.ends_with("ch")
        || word.ends_with("sh")
    {
        return format!("{word}es");
    }
    format!("{word}s")
}

/// Whether the last char of `stem` is a consonant. Empty stems count as no.
fn ends_with_consonant(stem: &str) -> bool {
    stem.chars()
        .last()
        .is_some_and(|c| !matches!(c.to_ascii_lowercase(), 'a' | 'e' | 'i' | 'o' | 'u'))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn plural_formats_count_and_pair() {
        assert_eq!(plural(0, "file", "files"), "0 files");
        assert_eq!(plural(1, "file", "files"), "1 file");
        assert_eq!(plural(2, "file", "files"), "2 files");
    }

    #[test]
    fn plural_keeps_irregular_forms() {
        assert_eq!(plural(0, "child", "children"), "0 children");
        assert_eq!(plural(1, "child", "children"), "1 child");
        assert_eq!(plural(2, "child", "children"), "2 children");
        assert_eq!(plural(2, "person", "people"), "2 people");
    }

    #[test]
    fn plural_with_empty_noun_keeps_only_count() {
        assert_eq!(plural(0, "", ""), "0");
        assert_eq!(plural(1, "", ""), "1");
        assert_eq!(plural(2, "", ""), "2");
    }

    #[test]
    fn plural_auto_adds_s() {
        assert_eq!(plural_auto(0, "file"), "0 files");
        assert_eq!(plural_auto(1, "file"), "1 file");
        assert_eq!(plural_auto(2, "file"), "2 files");
    }

    #[test]
    fn plural_auto_handles_y() {
        assert_eq!(plural_auto(0, "city"), "0 cities");
        assert_eq!(plural_auto(1, "city"), "1 city");
        assert_eq!(plural_auto(2, "city"), "2 cities");
        // Vowel + y is the exception: it only takes s.
        assert_eq!(plural_auto(2, "day"), "2 days");
    }

    #[test]
    fn plural_auto_handles_sibilants() {
        for word in ["bus", "box", "waltz", "match", "wish"] {
            assert_eq!(plural_auto(2, word), format!("2 {word}es"));
        }
        assert_eq!(plural_auto(1, "match"), "1 match");
    }

    #[test]
    fn noun_drops_count() {
        assert_eq!(noun(0, "match"), "matches");
        assert_eq!(noun(1, "match"), "match");
        assert_eq!(noun(2, "match"), "matches");
    }

    #[test]
    fn noun_empty_stays_empty() {
        assert_eq!(noun(0, ""), "");
        assert_eq!(noun(1, ""), "");
        assert_eq!(noun(2, ""), "");
    }
}
