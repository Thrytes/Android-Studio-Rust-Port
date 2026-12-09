//! Case conversion for identifiers (Switch Case actions).
//!
//! Everything here is char based, never byte based: slicing at byte offsets is
//! the usual way identifier helpers panic on non-ASCII input, and this module
//! must never panic. Words are the shared currency - split once, then re-join
//! in whatever style the caller wants.

/// Split `text` into words on separators, case changes and digit boundaries.
///
/// Separators are anything non-alphanumeric, so snake_case, kebab-case and
/// whitespace all fall out of the same rule. Acronym runs stay together until
/// a lowercase letter proves where the next word starts: `HTTPServer` becomes
/// `HTTP` + `Server`, not `H` + `T` + `T` + `P` + `Server`.
pub fn split_words(text: &str) -> Vec<String> {
    let mut words = Vec::new();
    for segment in text.split(|c: char| !c.is_alphanumeric()) {
        if segment.is_empty() {
            continue;
        }
        split_segment(segment, &mut words);
    }
    words
}

/// Split one separator-free run into its case/digit sub-words.
fn split_segment(segment: &str, words: &mut Vec<String>) {
    let chars: Vec<char> = segment.chars().collect();
    let mut start = 0;
    for i in 1..chars.len() {
        if is_boundary(&chars, i) {
            words.push(chars[start..i].iter().collect());
            start = i;
        }
    }
    words.push(chars[start..].iter().collect());
}

/// Whether position `i` starts a new word inside a separator-free run.
fn is_boundary(chars: &[char], i: usize) -> bool {
    let prev = chars[i - 1];
    let cur = chars[i];
    // A digit run is its own word: abc123def -> abc | 123 | def.
    if prev.is_numeric() != cur.is_numeric() {
        return true;
    }
    // camelCase: the capital that follows a lowercase letter starts a word.
    if cur.is_uppercase() && prev.is_lowercase() {
        return true;
    }
    // End of an acronym: split before its last capital, so HTTPServer ->
    // HTTP | Server while plain capitals (ABC) stay one word.
    cur.is_uppercase()
        && prev.is_uppercase()
        && chars.get(i + 1).map_or(false, |next| next.is_lowercase())
}

/// Join words as camelCase; the first word is fully lowercased.
pub fn to_camel(words: &[String]) -> String {
    let mut out = String::new();
    for (index, word) in words.iter().enumerate() {
        let lower = word.to_lowercase();
        if index == 0 {
            out.push_str(&lower);
        } else {
            out.push_str(&capitalize(&lower));
        }
    }
    out
}

/// Join words as PascalCase.
pub fn to_pascal(words: &[String]) -> String {
    words
        .iter()
        .map(|word| capitalize(&word.to_lowercase()))
        .collect()
}

/// Join words as snake_case.
pub fn to_snake(words: &[String]) -> String {
    join_lower(words, "_")
}

/// Join words as kebab-case.
pub fn to_kebab(words: &[String]) -> String {
    join_lower(words, "-")
}

/// Join words as CONSTANT_CASE.
pub fn to_constant(words: &[String]) -> String {
    let upper: Vec<String> = words.iter().map(|word| word.to_uppercase()).collect();
    upper.join("_")
}

/// Swap the case of every cased character, leaving everything else alone.
pub fn toggle_case(text: &str) -> String {
    let mut out = String::with_capacity(text.len());
    for c in text.chars() {
        if c.is_uppercase() {
            out.extend(c.to_lowercase());
        } else if c.is_lowercase() {
            out.extend(c.to_uppercase());
        } else {
            out.push(c);
        }
    }
    out
}

/// Lowercase every word and join with `separator`.
fn join_lower(words: &[String], separator: &str) -> String {
    let lowered: Vec<String> = words.iter().map(|word| word.to_lowercase()).collect();
    lowered.join(separator)
}

/// Uppercase the first character, keeping the rest as is.
///
/// `to_uppercase` can expand one char into several (`ß` -> `SS`), so the head
/// is collected rather than assumed to be one char.
fn capitalize(word: &str) -> String {
    let mut chars = word.chars();
    match chars.next() {
        None => String::new(),
        Some(first) => {
            let mut out: String = first.to_uppercase().collect();
            out.push_str(chars.as_str());
            out
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn words(items: &[&str]) -> Vec<String> {
        items.iter().map(|item| item.to_string()).collect()
    }

    #[test]
    fn splits_acronyms_camel_case_and_digits() {
        assert_eq!(split_words("HTTPServer"), words(&["HTTP", "Server"]));
        assert_eq!(split_words("myURLValue"), words(&["my", "URL", "Value"]));
        assert_eq!(split_words("abc123def"), words(&["abc", "123", "def"]));
    }

    #[test]
    fn splits_snake_kebab_and_blank_input() {
        assert_eq!(split_words("hello_world"), words(&["hello", "world"]));
        assert_eq!(split_words("hello-world"), words(&["hello", "world"]));
        assert_eq!(split_words(""), Vec::<String>::new());
        assert_eq!(split_words("   "), Vec::<String>::new());
    }

    #[test]
    fn converts_each_case() {
        let input = words(&["HTTP", "Server", "2"]);
        assert_eq!(to_camel(&input), "httpServer2");
        assert_eq!(to_pascal(&input), "HttpServer2");
        assert_eq!(to_snake(&input), "http_server_2");
        assert_eq!(to_kebab(&input), "http-server-2");
        assert_eq!(to_constant(&input), "HTTP_SERVER_2");
    }

    #[test]
    fn round_trips_between_styles() {
        let first = words(&["http", "server", "2"]);
        // Splitting a rendered style gives the same words once case is folded.
        let normalized = |text: &str| -> Vec<String> {
            split_words(text)
                .iter()
                .map(|word| word.to_lowercase())
                .collect()
        };
        assert_eq!(normalized(&to_snake(&first)), first);
        assert_eq!(normalized(&to_camel(&first)), first);
        assert_eq!(normalized(&to_pascal(&first)), first);
        // snake -> camel -> snake preserves the exact text.
        let camel = to_camel(&first);
        assert_eq!(to_snake(&split_words(&camel)), to_snake(&first));
    }

    #[test]
    fn toggles_case_per_char() {
        assert_eq!(toggle_case("ÄbC"), "äBc");
        assert_eq!(toggle_case("a1B-"), "A1b-");
        assert_eq!(toggle_case(""), "");
    }

    #[test]
    fn empty_inputs_stay_empty() {
        let none: &[String] = &[];
        assert_eq!(to_camel(none), "");
        assert_eq!(to_pascal(none), "");
        assert_eq!(to_snake(none), "");
        assert_eq!(to_kebab(none), "");
        assert_eq!(to_constant(none), "");
    }
}
